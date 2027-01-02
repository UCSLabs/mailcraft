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
    assert!(request.calendars && request.background);
    assert!(request.changes.is_none());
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
    let (read, from, to) =
        read_stretch(&found(&EwsDirectoryRequest { account, email: ME.into(), from: window.0 - 1, to: window.1 + 1, ..Default::default() })).unwrap();
    a.ews_calendar_was_read(read, from, to, crate::now_ms());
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

/// The owner saved a new password in Account Settings while the read went with the one before: only
/// the one the read went with was turned down, so the new one stays and the account isn't held back.
#[test]
fn a_password_typed_meanwhile_is_kept_when_the_one_before_is_turned_down() {
    let (mut a, account, _) = app(|request| EwsDirectoryResult { account: request.account, auth_refused: true, ..Default::default() });
    assert!(a.ews_calendar_tick_at(0.0));
    a.adopt_password(account, "a newer password".into());
    a.poll_ews_calendar(1.0);
    assert_eq!(a.passwords.get(&account).map(|p| p.to_string()).as_deref(), Some("a newer password"));
    assert!(!a.jmap_refused.contains(&account) && !a.ews_refused.contains(&account), "the new one wasn't tried");
    assert!(!a.session.mailbox.account(account).unwrap().sign_in_needed);
    // The next read goes with it.
    assert!(a.ews_calendar_tick_at(2.0));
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

/// A read whose calendar the merge refused is no read of those days: they are read again (#962).
#[test]
fn a_read_the_merge_refused_is_not_taken_for_read() {
    let (mut a, account, _) = app(|request| {
        let mut result = found(request);
        result.events[0].calendar = "no such id".into();
        result
    });
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    assert!(a.ews_calendar.failures.contains_key(&(account, Vec::new())));
}

/// What a read of the server the account was set to before brings is nobody's: not even a
/// password it turned down (#962).
#[test]
fn an_answer_from_the_server_the_account_had_before_is_dropped() {
    let (mut a, account, _) = app(|request| EwsDirectoryResult {
        account: request.account,
        url: "https://old.example.org/EWS/Exchange.asmx".into(),
        auth_refused: true,
        ..Default::default()
    });
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    assert!(a.passwords.contains_key(&account));
}

/// Nor what a read signed in as the user name the account had before brings (#962).
#[test]
fn an_answer_for_the_user_name_the_account_had_before_is_dropped() {
    let (mut a, account, _) = app(|request| EwsDirectoryResult {
        account: request.account,
        url: request.url.clone(),
        username: "someone-else".into(),
        auth_refused: true,
        ..Default::default()
    });
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    assert!(a.passwords.contains_key(&account));
}

/// Nor what a read that began with another trusted certificate says of the sign-in (#1556 review).
#[test]
fn a_password_turned_down_with_another_certificate_is_kept() {
    let (mut a, account, _) = app(|request| EwsDirectoryResult { account: request.account, auth_refused: true, ..Default::default() });
    assert!(a.ews_calendar_tick_at(0.0));
    a.session.mailbox.account_mut(account).unwrap().ews.as_mut().unwrap().trusted = "ab".repeat(32);
    a.poll_ews_calendar(1.0);
    assert!(a.passwords.contains_key(&account));
    assert!(!a.session.mailbox.account(account).unwrap().sign_in_needed);
}

/// A result dropped as another server's or user's is a read that failed: it waits as one does, and
/// is not asked again on every tick (#962).
#[test]
fn a_dropped_answer_counts_as_a_failed_read() {
    let (mut a, account, _) = app(|request| EwsDirectoryResult {
        account: request.account,
        url: request.url.clone(),
        username: "someone-else".into(),
        ..Default::default()
    });
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    assert!(a.ews_calendar.failures.contains_key(&(account, Vec::new())));
}

/// A mailbox whose servers the owner hasn't confirmed reads nothing (#2418).
#[test]
fn an_unconfirmed_mailbox_reads_nothing() {
    let (mut a, _, asked) = app(found);
    a.unconfirmed = true;
    assert!(!a.ews_calendar_tick_at(0.0));
    assert!(asked.borrow().is_empty());
    a.unconfirmed = false;
    assert!(a.ews_calendar_tick_at(0.0));
}

/// The selection that keeps failing keeps its count: when the next failure comes after the
/// longest wait (ten minutes), the entry is not pruned for being old and the backoff does not
/// start over at a minute — while an inactive selection's old entry is still let go (#1270
/// review).
#[test]
fn a_selection_that_keeps_failing_keeps_its_failure_count() {
    let (mut a, account, _) = app(found);
    a.ews_calendar.failures.insert((account, Vec::new()), (5, 0.0));
    a.ews_calendar.failures.insert((account, vec!["pf-other".to_owned()]), (2, 0.0));
    a.ews_calendar_failed(account, Vec::new(), 700_000.0);
    assert_eq!(a.ews_calendar.failures.get(&(account, Vec::new())).map(|(n, _)| *n), Some(6), "the count goes on");
    assert!(!a.ews_calendar.failures.contains_key(&(account, vec!["pf-other".to_owned()])), "an inactive selection's old wait is let go");
}

/// Another mailbox takes the place of the open one: a read in flight is called off, and what was
/// read and failed is forgotten, since its account ids may name others there (#2418).
#[test]
fn another_mailbox_forgets_the_reads() {
    let (mut a, account, asked) = app(found);
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    a.ews_calendar_failed(account, Vec::new(), 1.0);
    a.clear_jobs_on_replace();
    assert!(a.ews_calendar.read.is_empty() && a.ews_calendar.failures.is_empty());
    assert!(a.ews_calendar_tick_at(MINUTE), "read again, not taken as read lately");
    assert_eq!(asked.borrow().len(), 2);
    let cancel = a.ews_calendar.job.as_ref().map(|job| job.cancel.clone()).unwrap();
    a.clear_jobs_on_replace();
    assert!(cancel.load(Ordering::Relaxed) && !a.ews_calendar_reading());
}

/// Removing MailCraft's data calls off a read in flight: it goes with the password (#2418).
#[test]
fn removing_the_data_calls_the_read_off() {
    struct Wipe;
    impl crate::data_removal::DataWipe for Wipe {
        fn erase(&self, _: Option<&std::path::Path>) -> crate::data_removal::WipeReport {
            crate::data_removal::WipeReport::default()
        }
    }
    let (mut a, _, _) = app(found);
    a.services.data_wipe = Some(Box::new(Wipe));
    assert!(a.ews_calendar_tick_at(0.0));
    let cancel = a.ews_calendar.job.as_ref().map(|job| job.cancel.clone()).unwrap();
    a.remove_all_data().unwrap();
    assert!(cancel.load(Ordering::Relaxed) && !a.ews_calendar_reading());
}

/// A run whose calendar list or a calendar of it came in part (the server had more than is taken,
/// the run's budget was spent, or it stopped) doesn't count its stretch as read: the days on
/// screen are read again (#2418).
#[test]
fn a_stretch_that_came_in_part_is_not_read() {
    let whole = found(&EwsDirectoryRequest { account: 7, email: ME.into(), from: 0, to: 86_400 * 30, ..Default::default() });
    assert!(read_stretch(&whole).is_some());
    let mut events = whole.clone();
    events.events.iter_mut().for_each(|download| download.complete = false);
    assert_eq!(read_stretch(&events), None);
    let public = EwsDirectoryResult { public_unread: true, ..whole.clone() };
    assert_eq!(read_stretch(&public), None, "a public calendar picked and not read");
    let mut list = whole;
    list.calendars.iter_mut().for_each(|calendars| calendars.complete = false);
    assert_eq!(read_stretch(&list), None);
}

/// A public folder's wider stretch doesn't count the account's own calendar as read for it.
#[test]
fn the_stretch_read_is_what_every_calendar_was_read_for() {
    let mut result = found(&EwsDirectoryRequest { account: 7, email: ME.into(), from: 1_000, to: 2_000, ..Default::default() });
    let mut wider = result.events[0].clone();
    (wider.from, wider.to) = (100, 9_000);
    result.events.push(wider);
    assert_eq!(read_stretch(&result), Some((7, 1_000, 2_000)));
    (result.events[1].from, result.events[1].to) = (3_000, 9_000);
    assert_eq!(read_stretch(&result), None);
}

/// A read of the days on screen that came in part is not taken for read.
#[test]
fn a_part_of_the_days_on_screen_is_not_taken_for_read() {
    let (mut a, account, _) = app(|request| {
        let mut result = found(request);
        result.events.iter_mut().for_each(|download| download.complete = false);
        result
    });
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    assert!(a.ews_calendar.partial.contains_key(&account) && !a.ews_calendar.failures.contains_key(&(account, Vec::new())));
    assert!(!a.ews_calendar_tick_at(2.0), "the same days wait a moment");
    // Other days don't wait for it.
    for _ in 0..8 {
        a.session.run("view.next", &serde_json::json!({})).unwrap();
    }
    assert!(a.ews_calendar_tick_at(3.0));
    a.poll_ews_calendar(4.0);
    // Both came in part, and going back finds the first still waiting.
    for _ in 0..8 {
        a.session.run("view.previous", &serde_json::json!({})).unwrap();
    }
    assert!(!a.ews_calendar_tick_at(5.0));
    // Its wait over, they are read again.
    assert!(a.ews_calendar_tick_at(MINUTE + 2.0));
}

/// A Send/Receive that read the days whole ends their wait too.
#[test]
fn days_a_send_receive_read_wait_no_longer_for_an_earlier_part() {
    let (mut a, account, _) = app(|request| {
        let mut result = found(request);
        result.events.iter_mut().for_each(|download| download.complete = false);
        result
    });
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    let window = a.session.calendar_window();
    a.ews_calendar_was_read(account, window.0 - 1, window.1 + 1, 2.0);
    assert!(a.ews_calendar.partial.get(&account).is_none_or(Vec::is_empty));
}

/// Days read whole since don't wait for an older read of a longer stretch that came in part.
#[test]
fn days_read_whole_inside_a_partial_stretch_no_longer_wait() {
    let (mut a, account, _) = app(|request| {
        let mut result = found(request);
        result.events.iter_mut().for_each(|download| download.complete = false);
        result
    });
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    let window = a.session.calendar_window();
    a.ews_calendar_was_read(account, window.0 + 1, window.1 - 1, 2.0);
    let parts = &a.ews_calendar.partial[&account];
    assert!(!parts.iter().any(|part| part.holds((window.0 + 1, window.1 - 1), 3.0)));
    assert!(parts.iter().any(|part| part.holds(window, 3.0)), "the rest still waits");
}

/// A read of the own calendars alone says nothing of a public calendar picked after it: opening
/// the folder starts its first read at once, while an unchanged selection still holds the days
/// back for the minutes a whole read keeps them (#1270 review).
#[test]
fn a_folder_picked_after_a_whole_read_is_read_at_once() {
    let (mut a, account, _) = app(found);
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    assert!(!a.ews_calendar_tick_at(2.0), "the same selection waits out the minutes");
    a.session.mailbox.account_mut(account).unwrap().opened_public.push(mailcraft_model::PublicFolder {
        id: "pf-1".into(),
        name: "Holidays".into(),
        kind: mailcraft_model::PublicFolderKind::Calendar,
    });
    assert!(a.ews_calendar_tick_at(3.0), "a folder picked since is read at once");
}

/// A whole read of the own calendars doesn't end the wait of a public calendar's days that came
/// in part: the selections differ (#1270 review).
#[test]
fn a_read_of_other_picks_leaves_a_partial_stretch_waiting() {
    let (mut a, account, _) = app(|request| {
        let mut result = found(request);
        result.events.iter_mut().for_each(|download| download.complete = false);
        result
    });
    a.session.mailbox.account_mut(account).unwrap().opened_public.push(mailcraft_model::PublicFolder {
        id: "pf-1".into(),
        name: "Holidays".into(),
        kind: mailcraft_model::PublicFolderKind::Calendar,
    });
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    let window = a.session.calendar_window();
    a.session.mailbox.account_mut(account).unwrap().opened_public.clear();
    a.ews_calendar_was_read(account, window.0 - 1, window.1 + 1, 2.0);
    assert!(
        a.ews_calendar.partial.get(&account).is_some_and(|parts| !parts.is_empty()),
        "a read without that pick leaves its partial record standing"
    );
}

/// Two reads that overlap have a window read whole between them; a gap keeps it waiting.
#[test]
fn days_two_reads_have_between_them_no_longer_wait() {
    let (mut a, account, _) = app(|request| {
        let mut result = found(request);
        result.events.iter_mut().for_each(|download| download.complete = false);
        result
    });
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    let window = a.session.calendar_window();
    let middle = window.0.midpoint(window.1);
    a.ews_calendar_was_read(account, window.0 - 10, middle, 2.0);
    a.ews_calendar_was_read(account, middle + 1, window.1 + 10, 3.0);
    assert!(a.ews_calendar.partial[&account].iter().any(|part| part.holds(window, 4.0)), "a gap");
    a.ews_calendar_was_read(account, middle, middle + 1, 4.0);
    assert!(!a.ews_calendar.partial[&account].iter().any(|part| part.holds(window, 5.0)));
}

/// A list of calendars the merge doesn't take whole is not taken for read.
#[test]
fn calendars_the_merge_does_not_take_are_not_taken_for_read() {
    let (mut a, account, _) = app(|request| {
        let mut result = found(request);
        result.calendars.iter_mut().for_each(|list| list.calendars.clear());
        result.events.clear();
        result
    });
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    assert!(a.ews_calendar.partial.contains_key(&account) && !a.ews_calendar.read.contains_key(&account));
}

/// The wait of a public calendar that keeps coming in part is its own: closing it changes what a
/// retry is for, and the account's own calendars no longer wait for it (#1365 review).
#[test]
fn a_closed_public_calendar_takes_its_retry_wait_with_it() {
    let (mut a, account, _) = app(|request| {
        let mut result = found(request);
        result.events.iter_mut().for_each(|download| download.complete = false);
        result
    });
    a.session.mailbox.account_mut(account).unwrap().opened_public = vec![mailcraft_model::PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: mailcraft_model::PublicFolderKind::Calendar,
    }];
    // Four partial reads of the picked calendar grow its wait: a minute, two, four, eight.
    let mut t = 0.0;
    for times in 1..=4u32 {
        assert!(a.ews_calendar_tick_at(t), "read {times} starts");
        a.poll_ews_calendar(t + 1.0);
        assert!(a.ews_calendar.partial.contains_key(&account), "the days on screen came in part");
        assert!(!a.ews_calendar_tick_at(t + 2.0), "the same days wait their moment after read {times}");
        t += 2.0 + 60_000.0 * f64::from(1u32 << (times - 1));
    }
    // The owner closes the public calendar: the wait was for that read's calendars alone.
    a.session.mailbox.account_mut(account).unwrap().opened_public.clear();
    assert!(a.ews_calendar_tick_at(t), "a read without the closed calendar starts at once");
    a.poll_ews_calendar(t + 1.0);
    assert!(!a.ews_calendar_tick_at(t + 2.0), "its own days wait a moment too");
    // And the own-only read counts from one again: a minute, not the grown wait of the closed
    // selection carried over (#1365 review).
    assert!(a.ews_calendar_tick_at(t + 1.0 + 61_000.0), "the own-only read waits a minute, not the old count");
}

/// A failed read waits by the selection it was made for: the error is about the calendars that
/// were picked for the read, so closing the one that couldn't be read leaves the rest to start
/// at once, while a selection that keeps failing keeps growing its backoff as before (#1270
/// review).
#[test]
fn a_failing_public_calendar_takes_its_failure_wait_with_it() {
    let (mut a, account, _) = app(|request| {
        let mut result = found(request);
        result.errors = vec!["Couldn't read Team / Holidays".into()];
        result
    });
    a.session.mailbox.account_mut(account).unwrap().opened_public = vec![mailcraft_model::PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: mailcraft_model::PublicFolderKind::Calendar,
    }];
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    assert!(!a.ews_calendar_tick_at(30_000.0), "the failing selection waits its moment");
    // The owner closes the calendar that couldn't be read.
    a.session.mailbox.account_mut(account).unwrap().opened_public.clear();
    assert!(a.ews_calendar_tick_at(2.0), "a read without the closed calendar starts at once");
    a.poll_ews_calendar(3.0);
    assert!(!a.ews_calendar_tick_at(4.0), "and the selection that failed again keeps its own wait");
}

/// A public calendar that couldn't be read, where the account's own were, holds back the days of
/// that read alone: other days are read at once, and the same ones wait a little longer each
/// time (#3184 review).
#[test]
fn a_problem_of_a_public_calendar_alone_leaves_other_days_free() {
    let (mut a, account, asked) = app(|request| {
        let errors = vec!["Couldn't read Team / Holidays".into()];
        EwsDirectoryResult { errors, public_unread: true, public_only: true, ..found(request) }
    });
    a.session.mailbox.account_mut(account).unwrap().opened_public = vec![mailcraft_model::PublicFolder {
        id: "pf-holidays".into(),
        name: "Team / Holidays".into(),
        kind: mailcraft_model::PublicFolderKind::Calendar,
    }];
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    assert_eq!(a.status_msg.as_ref().map(|(text, _)| text.as_str()), Some("Couldn't read Team / Holidays"), "the owner is told");
    assert!(!a.ews_calendar_tick_at(30_000.0), "the same days wait their moment");
    assert!(a.ews_calendar_tick_at(MINUTE + 2.0));
    a.poll_ews_calendar(MINUTE + 3.0);
    assert!(!a.ews_calendar_tick_at(2.5 * MINUTE), "and twice as long after the second time");
    // Days the owner goes to that no read covered.
    a.execute("view.goToDate", json!({"date": "2028-03-06"})).unwrap();
    assert!(a.ews_calendar_tick_at(2.5 * MINUTE + 1.0), "the account's own days there aren't held back");
    a.poll_ews_calendar(2.5 * MINUTE + 2.0);
    let asked = asked.borrow();
    assert_eq!(asked.len(), 3);
    assert_ne!(asked[1].from, asked[2].from);
    assert_eq!(titles(&a).len(), 2, "both stretches' own appointments are here");
}

/// Closing a public calendar takes its cache away, and opening it again restores the selection
/// without the cache: the read of that selection is no read of what is shown now, and the first
/// read after reopening starts at once (#1270 review).
#[test]
fn a_reopened_public_calendar_is_not_held_back_by_the_read_of_its_removed_cache() {
    let (mut a, account, _) = app(found);
    a.session.mailbox.account_mut(account).unwrap().opened_public.push(mailcraft_model::PublicFolder {
        id: "pf-1".into(),
        name: "Holidays".into(),
        kind: mailcraft_model::PublicFolderKind::Calendar,
    });
    let mirror = a.session.mailbox.alloc_id();
    a.session.mailbox.calendars.push(mailcraft_model::Calendar {
        id: mirror,
        name: "Holidays".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: mailcraft_model::Origin { account, id: "pf-1".into(), ..Default::default() },
        ..Default::default()
    });
    let window = a.session.calendar_window();
    let picks = vec!["pf-1".to_owned()];
    a.ews_calendar_was_read(account, window.0, window.1, 0.0);
    assert!(a.ews_calendar_read_lately(account, window, 1.0, &picks), "the read holds the days while its cache stands");
    // (The close: the cache goes. The reopen: the selection comes back, the cache doesn't.)
    a.session.mailbox.calendars.retain(|c| c.id != mirror);
    assert!(!a.ews_calendar_read_lately(account, window, 2.0, &picks), "the same selection, without the cache the read left, is read again");
}

/// What a Send/Receive read is what its request asked for: a folder the owner opened while it was
/// under way was no part of it, and its first read waits for nothing (#1270 review).
#[test]
fn a_run_records_the_selection_its_request_was_made_with() {
    let (mut a, account, _) = app(found);
    let window = a.session.calendar_window();
    a.session.mailbox.account_mut(account).unwrap().opened_public.push(mailcraft_model::PublicFolder {
        id: "pf-1".into(),
        name: "Holidays".into(),
        kind: mailcraft_model::PublicFolderKind::Calendar,
    });
    // (The run's request was made before the folder was opened: its selection was empty.)
    a.ews_calendar_run_read(Some((account, window.0, window.1)), &[], &[], &json!({"calendarTaken": true}));
    let now_picks = a.ews_calendar_picks(account);
    assert_eq!(now_picks, ["pf-1"]);
    assert!(!a.ews_calendar_read_lately(account, window, 1.0, &now_picks), "the folder opened meanwhile is not read yet");
    assert!(a.ews_calendar_read_lately(account, window, 1.0, &[]), "the run's own selection is");
}

/// A pick's cache taken away — the folder closed, and opened again without it — takes the reads,
/// waits and failures that name the pick with it, while another selection's stay (#1270 review).
#[test]
fn a_removed_cache_takes_the_retry_records_of_its_pick_with_it() {
    let (mut a, account, _) = app(found);
    a.session.mailbox.account_mut(account).unwrap().opened_public.push(mailcraft_model::PublicFolder {
        id: "pf-1".into(),
        name: "Holidays".into(),
        kind: mailcraft_model::PublicFolderKind::Calendar,
    });
    let mirror = a.session.mailbox.alloc_id();
    a.session.mailbox.calendars.push(mailcraft_model::Calendar {
        id: mirror,
        name: "Holidays".into(),
        group: mailcraft_model::PUBLIC_GROUP.into(),
        origin: mailcraft_model::Origin { account, id: "pf-1".into(), ..Default::default() },
        ..Default::default()
    });
    a.ews_calendar_sweep(account);
    let picked = vec!["pf-1".to_owned()];
    a.ews_calendar.failures.insert((account, picked.clone()), (3, 1.0));
    a.ews_calendar.failures.insert((account, Vec::new()), (2, 1.0));
    a.ews_calendar.partial.entry(account).or_default().push(PartialRead {
        stretch: (0, 10),
        times: 1,
        at: 1.0,
        picks: picked.clone(),
        ..Default::default()
    });
    a.ews_calendar_sweep(account);
    assert_eq!(a.ews_calendar.failures.len(), 2, "a cache that stands keeps its records");
    // (The close takes the cache; the reopen restores the selection alone.)
    a.session.mailbox.calendars.retain(|c| c.id != mirror);
    a.ews_calendar_sweep(account);
    assert!(!a.ews_calendar.failures.contains_key(&(account, picked)), "the pick's failure wait went with its cache");
    assert!(a.ews_calendar.failures.contains_key(&(account, Vec::new())), "the own calendars' stays");
    assert!(a.ews_calendar.partial[&account].is_empty(), "and the pick's partial wait");
}

/// A pick that was never downloaded leaves no cache behind to be missed: closing it and opening
/// it again restores the very selection a failure was keyed by. The sweep tracks the selection
/// apart from the caches, so the closed selection's failure and retry waits go with it and the
/// reopened folder is read at once (#1270 review round 21).
#[test]
fn closing_an_undownloaded_pick_takes_its_waits_with_it() {
    let (mut a, account, _) = app(found);
    let open = |a: &mut MailApp| {
        a.session.mailbox.account_mut(account).unwrap().opened_public.push(mailcraft_model::PublicFolder {
            id: "pf-1".into(),
            name: "Holidays".into(),
            kind: mailcraft_model::PublicFolderKind::Calendar,
        });
    };
    open(&mut a);
    a.ews_calendar_sweep(account); // (the selection is noted; it has no cache)
    let picked = vec!["pf-1".to_owned()];
    a.ews_calendar.failures.insert((account, picked.clone()), (3, 1.0));
    a.ews_calendar.partial.entry(account).or_default().push(PartialRead {
        stretch: (0, 10),
        times: 1,
        at: 1.0,
        picks: picked.clone(),
        ..Default::default()
    });
    // (The close: the selection loses the pick that never had a cache.)
    a.session.mailbox.account_mut(account).unwrap().opened_public.clear();
    a.ews_calendar_sweep(account);
    assert!(!a.ews_calendar.failures.contains_key(&(account, picked.clone())), "the closed pick's failure wait went with the selection");
    assert!(a.ews_calendar.partial[&account].is_empty(), "and its partial wait");
    // (The reopen: the same selection stands again, and nothing of the old waits holds it.)
    open(&mut a);
    a.ews_calendar_sweep(account);
    assert!(!a.ews_calendar.failures.contains_key(&(account, picked)), "the reopened folder waits for nothing");
}

/// The close itself, not a later sweep, calls the folder off: closed and reopened between two
/// sweeps the selection stands as it was and the sweep can see nothing gone — only the close can
/// take the old retry's wait with it, so the reopened folder's read starts at the next tick
/// (#1270 review round 22).
#[test]
fn a_pick_closed_and_reopened_between_sweeps_is_read_at_once() {
    let (mut a, account, _) = app(found);
    let open = |a: &mut MailApp| {
        a.session.mailbox.account_mut(account).unwrap().opened_public.push(mailcraft_model::PublicFolder {
            id: "pf-1".into(),
            name: "Holidays".into(),
            kind: mailcraft_model::PublicFolderKind::Calendar,
        });
    };
    open(&mut a);
    a.ews_calendar_sweep(account); // (the selection is noted; it has no cache)
    let picked = vec!["pf-1".to_owned()];
    a.ews_calendar.failures.insert((account, picked.clone()), (3, 1.0));
    a.ews_calendar.partial.entry(account).or_default().push(PartialRead {
        stretch: (0, 10),
        times: 1,
        at: 1.0,
        picks: picked.clone(),
        ..Default::default()
    });
    // (The close, as the dialog runs it — and the reopen before any later sweep has looked.)
    a.execute("publicFolders.close", json!({"account": account, "id": "pf-1"})).unwrap();
    open(&mut a);
    // (The tick's own sweep sees the selection as it was noted; the wait stands gone because the
    // close took it, and the read starts.)
    assert!(
        a.ews_calendar_tick_at(2.0),
        "the reopened folder's read starts at once: {:?}",
        a.ews_calendar.failures.keys().cloned().collect::<Vec<_>>()
    );
}

/// A read whose cache was removed on its way — the folder was closed — records no failure for the
/// selection: reopened, the folder is read at once (#1270 review).
#[test]
fn an_answer_for_a_cache_removed_on_its_way_leaves_no_failure() {
    let (mut a, account, _) = app(found);
    let picked = vec!["pf-1".to_owned()];
    let (tx, rx) = std::sync::mpsc::channel();
    // (The read was asked for while the cache stood; nothing of it stands now.)
    a.ews_calendar.job = Some(Job {
        account,
        opening: a.session.openings(),
        stretch: (0, 10),
        picks: picked.clone(),
        caches: vec![("pf-1".to_owned(), 777)],
        selection: 0,
        secret: Default::default(),
        signer: None,
        cancel: Arc::default(),
        rx,
    });
    let result = EwsDirectoryResult {
        account,
        email: ME.into(),
        url: "https://mail.example.org/EWS/Exchange.asmx".into(),
        errors: vec!["The server said no.".into()],
        ..Default::default()
    };
    tx.send(result).unwrap();
    a.poll_ews_calendar(5.0);
    assert!(a.ews_calendar.failures.is_empty(), "no wait for a cache that isn't there: {:?}", a.ews_calendar.failures);
}

/// A pick that was never downloaded has no cache for the read to carry: closing it on the read's
/// way leaves no cache behind to be missed. The picks themselves are checked too — the closed
/// folder's answer records no failure, and reopened, it is read at once. A selection that stands
/// as it was keeps its backoff (#1270 review round 20).
#[test]
fn an_answer_for_a_pick_closed_on_its_way_without_a_cache_leaves_no_failure() {
    let picked = vec!["pf-1".to_owned()];
    let refused = |account: Id| EwsDirectoryResult {
        account,
        email: ME.into(),
        url: "https://mail.example.org/EWS/Exchange.asmx".into(),
        errors: vec!["The server said no.".into()],
        ..Default::default()
    };
    // (The read was asked for while pf-1 was picked — with no mirror, so it carried no cache.
    // By the answer's time the owner has closed the folder: nothing picks pf-1 any more.)
    let (mut a, account, _) = app(found);
    let (tx, rx) = std::sync::mpsc::channel();
    a.ews_calendar.job = Some(Job {
        account,
        opening: a.session.openings(),
        stretch: (0, 10),
        picks: picked.clone(),
        caches: Vec::new(),
        selection: 0,
        secret: Default::default(),
        signer: None,
        cancel: Arc::default(),
        rx,
    });
    tx.send(refused(account)).unwrap();
    a.poll_ews_calendar(5.0);
    assert!(a.ews_calendar.failures.is_empty(), "no wait for a folder the owner closed: {:?}", a.ews_calendar.failures);
    // (The same read with the pick still open: an unchanged selection keeps its backoff.)
    let (mut b, account, _) = app(found);
    b.session.mailbox.account_mut(account).unwrap().opened_public.push(mailcraft_model::PublicFolder {
        id: "pf-1".into(),
        name: "Holidays".into(),
        kind: mailcraft_model::PublicFolderKind::Calendar,
    });
    let (tx, rx) = std::sync::mpsc::channel();
    b.ews_calendar.job = Some(Job {
        account,
        opening: b.session.openings(),
        stretch: (0, 10),
        picks: picked.clone(),
        caches: Vec::new(),
        selection: 0,
        secret: Default::default(),
        signer: None,
        cancel: Arc::default(),
        rx,
    });
    tx.send(refused(account)).unwrap();
    b.poll_ews_calendar(5.0);
    assert!(b.ews_calendar.failures.contains_key(&(account, picked)), "the selection that stands keeps its wait: {:?}", b.ews_calendar.failures);
}

/// A Send/Receive that read the calendar ends the wait of the failures of its selection, as a
/// calendar-only read does (#1270 review).
#[test]
fn a_send_receive_that_read_the_calendar_clears_its_selections_failure_wait() {
    let (mut a, account, _) = app(found);
    let window = a.session.calendar_window();
    a.ews_calendar.failures.insert((account, Vec::new()), (5, 0.0));
    a.ews_calendar.failures.insert((account, vec!["pf-other".to_owned()]), (2, 0.0));
    a.ews_calendar_run_read(Some((account, window.0, window.1)), &[], &[], &json!({"calendarTaken": true}));
    assert!(!a.ews_calendar.failures.contains_key(&(account, Vec::new())), "the selection that was read goes on from nothing");
    assert!(a.ews_calendar.failures.contains_key(&(account, vec!["pf-other".to_owned()])), "another selection's stays");
}

/// Closing a pick while a read of its stretch is in flight calls that read off with the
/// folder: its answer or failure would arrive against the records the close cleared, and its
/// failure would else restore the retry hold the reopened folder now waits on. A read that
/// covers other picks keeps its way (#1270 review round 40).
#[test]
fn closing_a_pick_while_a_read_covers_it_calls_that_read_off() {
    let (mut a, account, _) = app(found);
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    a.ews_calendar.job = Some(Job {
        account,
        opening: a.session.openings(),
        stretch: (0, 10),
        picks: vec!["pf-1".to_owned()],
        caches: Vec::new(),
        selection: 0,
        secret: Default::default(),
        signer: None,
        cancel: Arc::clone(&cancel),
        rx,
    });
    a.ews_calendar_pick_closed(account, "pf-1");
    assert!(a.ews_calendar.job.is_none(), "the read over the closed pick is gone");
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed), "and the read is told to stop");
    let _ = tx; // (Its answer finds no receiver: nothing of it records a wait.)
    a.poll_ews_calendar(5.0);
    assert!(a.ews_calendar.failures.is_empty(), "the stopped read leaves no hold behind: {:?}", a.ews_calendar.failures);
    // (A read of the same account over other picks keeps its way.)
    let (mut b, account, _) = app(found);
    let (_tx, rx) = std::sync::mpsc::channel();
    b.ews_calendar.job = Some(Job {
        account,
        opening: b.session.openings(),
        stretch: (0, 10),
        picks: vec!["pf-2".to_owned()],
        caches: Vec::new(),
        selection: 0,
        secret: Default::default(),
        signer: None,
        cancel: Arc::default(),
        rx,
    });
    b.ews_calendar_pick_closed(account, "pf-1");
    assert!(b.ews_calendar.job.is_some(), "a read that covers another pick is this close's business");
    // (A read covering the closed pick beside another goes with the close too: its answer
    // arrives against the records the close just cleared, the same as a read of the pick
    // alone. Letting it stand would re-arm the retry hold the reopened folder now waits on
    // (#1270 review round 41).)
    let (mut c, account, _) = app(found);
    let (_tx, rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
    c.ews_calendar.job = Some(Job {
        account,
        opening: c.session.openings(),
        stretch: (0, 10),
        picks: vec!["pf-1".to_owned(), "pf-2".to_owned()],
        caches: Vec::new(),
        selection: 0,
        secret: Default::default(),
        signer: None,
        cancel: Arc::clone(&cancel),
        rx,
    });
    c.ews_calendar_pick_closed(account, "pf-1");
    assert!(c.ews_calendar.job.is_none(), "a read that also covers the closed pick goes with the close");
    assert!(cancel.load(std::sync::atomic::Ordering::Relaxed), "and that read is told to stop too");
}

/// Two accounts show the same folder and it is closed without naming an account, or with its
/// number written as 1.0: what is under way and noted for the other account stands (#3184 review).
#[test]
fn closing_a_folder_leaves_another_accounts_read_of_it_alone() {
    for named in [false, true] {
        let (mut a, account, _) = app(found);
        let server = EwsServer { url: "https://mail.example.org/EWS/Exchange.asmx".into(), ..Default::default() };
        let other = a.session.mailbox.add_account(Account {
            email: "ben@example.org".into(),
            kind: AccountKind::Exchange,
            ews: Some(server),
            ..Default::default()
        });
        for id in [account, other] {
            a.session.mailbox.account_mut(id).unwrap().opened_public.push(mailcraft_model::PublicFolder {
                id: "pf-1".into(),
                name: "Holidays".into(),
                kind: mailcraft_model::PublicFolderKind::Calendar,
            });
            a.ews_calendar.failures.insert((id, vec!["pf-1".to_owned()]), (1, 1.0));
        }
        let (_tx, rx) = std::sync::mpsc::channel();
        a.ews_calendar.job = Some(Job {
            account: other,
            opening: a.session.openings(),
            stretch: (0, 10),
            picks: vec!["pf-1".to_owned()],
            caches: Vec::new(),
            selection: 0,
            secret: Default::default(),
            signer: None,
            cancel: Arc::default(),
            rx,
        });
        let params = if named { json!({"id": "pf-1", "account": account as f64}) } else { json!({"id": "pf-1"}) };
        a.execute("publicFolders.close", params).unwrap();
        assert!(a.session.mailbox.account(account).unwrap().opened_public.is_empty());
        assert!(a.ews_calendar.job.is_some(), "the other account's read goes on");
        assert_eq!(a.ews_calendar.failures.keys().map(|(id, _)| *id).collect::<Vec<_>>(), [other]);
    }
}

/// A folder never downloaded, closed by an undo and picked again by a redo while a read is on its
/// way: the read's failure is about the selection that ended, and the folder picked again waits
/// for nothing (#3184 review).
#[test]
fn a_pick_undone_and_redone_during_a_read_does_not_take_its_wait_over() {
    let (mut a, account, _) = app(|request| EwsDirectoryResult { errors: vec!["The server said no.".into()], ..found(request) });
    let folder = mailcraft_model::PublicFolder { id: "pf-1".into(), name: "Holidays".into(), kind: mailcraft_model::PublicFolderKind::Calendar };
    a.session.public_folders.entry(account).or_default().folders = Some(vec![folder]);
    a.execute("publicFolders.open", json!({"account": account, "id": "pf-1"})).unwrap();
    assert!(a.ews_calendar_tick_at(0.0));
    a.execute("edit.undo", json!({})).unwrap();
    assert!(a.ews_calendar_picks(account).is_empty());
    a.execute("edit.redo", json!({})).unwrap();
    assert_eq!(a.ews_calendar_picks(account), ["pf-1"]);
    a.poll_ews_calendar(1.0);
    assert!(a.ews_calendar.job.is_none() && a.ews_calendar.failures.is_empty(), "{:?}", a.ews_calendar.failures);
    assert!(a.ews_calendar_tick_at(2.0), "it is read at once");
    // (The failure of a selection that stands is waited out.)
    a.poll_ews_calendar(3.0);
    assert!(!a.ews_calendar_tick_at(4.0));
}

/// The wait of a read that failed before the undo goes with the selection the undo ended, picked
/// again or not; the wait of a selection nothing was closed in stays (#3184 review).
#[test]
fn a_pick_undone_and_redone_after_a_failed_read_waits_for_nothing() {
    let (mut a, account, _) = app(|request| EwsDirectoryResult { errors: vec!["The server said no.".into()], ..found(request) });
    let folder = mailcraft_model::PublicFolder { id: "pf-1".into(), name: "Holidays".into(), kind: mailcraft_model::PublicFolderKind::Calendar };
    a.session.public_folders.entry(account).or_default().folders = Some(vec![folder]);
    a.execute("publicFolders.open", json!({"account": account, "id": "pf-1"})).unwrap();
    assert!(a.ews_calendar_tick_at(0.0));
    a.poll_ews_calendar(1.0);
    assert!(!a.ews_calendar_tick_at(2.0), "the failed read is waited out");
    a.execute("edit.undo", json!({})).unwrap();
    a.execute("edit.redo", json!({})).unwrap();
    assert_eq!(a.ews_calendar_picks(account), ["pf-1"]);
    assert!(a.ews_calendar_tick_at(3.0), "the folder picked again is read at once");
}

/// A read started for an invitation looks at the selection as a scheduled one does: its failure
/// goes with a folder closed by an undo and picked again (CodeRabbit on #3184).
#[test]
fn a_pick_undone_and_redone_after_a_failed_read_for_an_invitation_waits_for_nothing() {
    let (mut a, account, _) = app(|request| EwsDirectoryResult { errors: vec!["The server said no.".into()], ..found(request) });
    let folder = mailcraft_model::PublicFolder { id: "pf-1".into(), name: "Holidays".into(), kind: mailcraft_model::PublicFolderKind::Calendar };
    a.session.public_folders.entry(account).or_default().folders = Some(vec![folder]);
    a.execute("publicFolders.open", json!({"account": account, "id": "pf-1"})).unwrap();
    a.ews_calendar_around(account, mailcraft_time::DateTime::from_timestamp(NOW, 0).date).unwrap();
    a.poll_ews_calendar(1.0);
    a.execute("edit.undo", json!({})).unwrap();
    a.execute("edit.redo", json!({})).unwrap();
    assert!(a.ews_calendar_tick_at(2.0), "the folder picked again is read at once");
}

/// A Send/Receive that read a folder after it was undone and picked again is a read of what is
/// shown now: the next look at the calendar doesn't take it for one of the selection that ended
/// (#3184 review).
#[test]
fn a_run_after_an_undo_and_a_redo_counts_as_read() {
    let (mut a, account, _) = app(found);
    let folder = mailcraft_model::PublicFolder { id: "pf-1".into(), name: "Holidays".into(), kind: mailcraft_model::PublicFolderKind::Calendar };
    a.session.public_folders.entry(account).or_default().folders = Some(vec![folder]);
    a.execute("publicFolders.open", json!({"account": account, "id": "pf-1"})).unwrap();
    a.ews_calendar_sweep(account);
    a.execute("edit.undo", json!({})).unwrap();
    a.execute("edit.redo", json!({})).unwrap();
    let window = a.session.calendar_window();
    a.ews_calendar_run_read(Some((account, window.0, window.1)), &["pf-1".to_owned()], &[], &json!({"calendarTaken": true}));
    a.ews_calendar_sweep(account);
    assert_eq!(a.ews_calendar.read[&account].len(), 1);
}
/// A question about the certificate of a server the account no longer names goes with it, when Undo
/// or Redo changed the server as when an edit did: the calendar is read again.
#[test]
fn a_certificate_question_goes_when_undo_or_redo_puts_another_server_back() {
    let (mut a, account, asked) = app(found);
    let other = "https://mail.elsewhere.example/EWS/Exchange.asmx";
    a.execute("account.edit", json!({"id": account, "ews": {"url": other}})).unwrap();
    for (command, server, now) in [("edit.undo", "https://mail.example.org/EWS/Exchange.asmx", 0.0), ("edit.redo", other, 60.0 * MINUTE)] {
        // The run with the server named now stopped at its certificate.
        a.ews_certificate.insert(account, "ab".repeat(32));
        a.jmap_refused.insert(account);
        a.ews_signed_in.insert(account, "ntlm".into());
        a.execute(command, json!({})).unwrap();
        assert_eq!(a.session.mailbox.account(account).and_then(|x| x.ews.as_ref()).map(|e| e.url.as_str()), Some(server), "{command}");
        assert!(!a.ews_certificate.contains_key(&account), "{command}: the question was the other server's");
        assert!(!a.ews_signed_in.contains_key(&account), "{command}: how it signed in was too");
        a.passwords.insert(account, "not-a-real-password".into());
        a.session.view.module = Module::Calendar;
        let before = asked.borrow().len();
        assert!(a.ews_calendar_tick_at(now), "{command}: the calendar is read");
        assert_eq!(asked.borrow().len(), before + 1);
        a.poll_ews_calendar(now);
    }
}
