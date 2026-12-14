// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reading calendars from a calendar server by itself (#209): whose password goes where, and what
//! the window does with a job's answer.

use std::sync::{Arc, Mutex};

use mailcraft_engine::Session;
use mailcraft_model::{
    Calendar, DavCalendar, DavChange, DavCollectionState, DavDownload, DavListing, DavProblem, DavRead, DavReadState, DavUploaded, DavUploadedItem,
    Id, Origin, Rights,
};
use serde_json::json;

use crate::{DavDone, DavJob, DavPushDone, DavPushJob, MailApp, Services};

const NOW: i64 = 1_791_993_600;
const HOME: &str = "https://dav.example.org";
const OTHER: &str = "https://cards.example.org";

fn app(separate: bool) -> (MailApp, Id) {
    let session = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0);
    let mut a = MailApp::new(session, Services::default());
    a.autosave = false;
    a.session.dav_enabled = true;
    let id = a.execute("account.add", json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}})).unwrap()["id"].as_u64().unwrap();
    a.execute("account.davSet", json!({"id": id, "calendarHomes": [format!("{HOME}/cal/ada/")], "separatePassword": separate})).unwrap();
    (a, id)
}

#[test]
fn the_mail_password_goes_only_to_a_home_of_the_settings_and_only_when_the_servers_share_it() {
    let (mut a, id) = app(false);
    assert_eq!(a.dav_password(id, HOME), None, "nothing is known yet");
    a.passwords.insert(id, "mail".into());
    assert_eq!(a.dav_password(id, HOME).as_deref(), Some("mail"));
    assert_eq!(a.dav_password(id, OTHER), None, "an origin the settings don't name");
    assert_eq!(a.dav_password(id, "https://evil.example.net"), None);
    // One held for the origin wins.
    a.dav_passwords.insert((id, HOME.into()), "own".into());
    assert_eq!(a.dav_password(id, HOME).as_deref(), Some("own"));
    // A held password for an origin that is no home is never given either.
    a.dav_passwords.insert((id, OTHER.into()), "x".into());
    assert_eq!(a.dav_password(id, OTHER), None);
    // The owner gave these servers a password of their own: the mail one never goes.
    let (mut a, id) = app(true);
    a.passwords.insert(id, "mail".into());
    assert_eq!(a.dav_password(id, HOME), None);
    a.dav_passwords.insert((id, HOME.into()), "own".into());
    assert_eq!(a.dav_password(id, HOME).as_deref(), Some("own"));
}

#[test]
fn a_password_is_held_only_while_no_forget_is_pending_for_its_name() {
    let (mut a, id) = app(true);
    let key = MailApp::dav_secret_key(a.session.mailbox.account(id).unwrap(), HOME).unwrap();
    a.dav_forget_queue.push(key.clone());
    assert!(a.dav_forget_pending(&key));
    assert!(!a.hold_dav_password(id, HOME, "pw"), "it waits");
    assert!(a.dav_passwords.is_empty());
    a.dav_forget_queue.clear();
    assert!(a.hold_dav_password(id, HOME, "pw"));
    assert_eq!(a.dav_passwords.get(&(id, HOME.to_string())).map(String::as_str), Some("pw"));
    assert!(!a.hold_dav_password(id, HOME, ""), "nothing empty");
    assert!(!a.hold_dav_password(id + 99, HOME, "pw"), "no account, no name");
}

#[test]
fn a_job_is_started_with_the_homes_passwords_and_its_answer_is_taken_in_once() {
    let (mut a, id) = app(false);
    a.passwords.insert(id, "mail".into());
    let jobs: Arc<Mutex<Vec<(String, Vec<String>)>>> = Arc::default();
    let seen = jobs.clone();
    a.services.dav = Some(Box::new(move |job: DavJob| {
        seen.lock().unwrap().push((format!("{job:?}"), job.passwords.keys().cloned().collect()));
        let (send, receive) = std::sync::mpsc::channel();
        let collection = format!("{HOME}/cal/ada/work/");
        let event = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20261201T100000Z\r\nDTEND:20261201T110000Z\r\nSUMMARY:Planning\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let download = DavDownload {
            account: job.ask.account,
            email: job.ask.email.clone(),
            server: job.ask.server.clone(),
            listing: Some(DavListing {
                calendars: vec![DavCalendar { href: collection.clone(), name: "Work".into(), ..Default::default() }],
                complete: true,
                capped: false,
                ..Default::default()
            }),
            collections: vec![DavRead {
                href: collection.clone(),
                state: DavReadState::Read,
                complete: true,
                changes: vec![DavChange { href: format!("{collection}a.ics"), etag: "\"1\"".into(), raw: Some(event.into()), gone: false }],
                members: Some(vec![format!("{collection}a.ics")]),
                ..Default::default()
            }],
            signed_in: vec![HOME.into()],
            ..Default::default()
        };
        send.send(DavDone { download }).unwrap();
        receive
    }));
    a.dav_tick();
    a.dav_tick();
    {
        let jobs = jobs.lock().unwrap();
        assert_eq!(jobs.len(), 1, "one at a time, and not again before it is time");
        assert_eq!(jobs[0].1, vec![HOME.to_string()]);
        assert!(!jobs[0].0.contains("mail"), "{}", jobs[0].0);
    }
    assert!(a.session.mailbox.events.values().any(|e| e.title == "Planning" && e.origin.account == id));
    // The account's mail password is not held under the origin: it is looked up at every job, by
    // the rule as it stands.
    assert!(a.dav_passwords.is_empty());
}

/// On by default, and still the host is asked for no read and no search until the owner gives an
/// account a calendar or contacts server (#209).
#[test]
fn an_untouched_install_asks_no_server_for_anything() {
    let mut session = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0);
    session.switch_dav(None);
    assert!(session.dav_enabled);
    let store = Arc::new(crate::dav_secret_read_tests::Store::default());
    let read = || store.asked.load(std::sync::atomic::Ordering::SeqCst);
    let mut a = MailApp::new(session, Services { secrets: Some(store.clone()), ..Services::default() });
    a.autosave = false;
    let started = Arc::new(Mutex::new(0usize));
    let (jobs, searches) = (started.clone(), started.clone());
    let contacts = Arc::new(Mutex::new(0usize));
    let books = contacts.clone();
    a.services.dav = Some(Box::new(move |job| {
        *jobs.lock().unwrap() += 1;
        *books.lock().unwrap() += usize::from(job.ask.contacts);
        std::sync::mpsc::channel().1
    }));
    a.services.dav_find = Some(Box::new(move |_| {
        *searches.lock().unwrap() += 1;
        std::sync::mpsc::channel().1
    }));
    let mut id = 0;
    for email in ["ada@icloud.com", "ada@fastmail.com", "ada@example.org"] {
        id = a.execute("account.add", json!({"email": email, "incoming": {"host": "imap.example.org"}})).unwrap()["id"].as_u64().unwrap();
        a.passwords.insert(id, "mail".into());
    }
    let look = |a: &mut MailApp| {
        for _ in 0..3 {
            a.dav.next = 0.0;
            a.dav_tick();
        }
    };
    look(&mut a);
    // Looking at the settings is not setting a server up.
    a.execute("ui.dialog", json!({"name": "davSettings", "id": id})).unwrap();
    assert!(a.dialog.is_some());
    look(&mut a);
    assert_eq!(*started.lock().unwrap(), 0);
    assert!(!a.dav.secrets.is_reading());
    assert_eq!(read(), 0, "nothing is looked up in the credential store");
    // (The same window does ask once there is a server.)
    a.execute("account.davSet", json!({"id": id, "calendarHomes": [format!("{HOME}/cal/ada/")]})).unwrap();
    look(&mut a);
    assert_eq!((*started.lock().unwrap(), *contacts.lock().unwrap()), (1, 0), "and only for what it keeps");
    // (And the store is asked once a server has a password of its own.)
    a.execute("account.davSet", json!({"id": id, "calendarHomes": [format!("{HOME}/cal/ada/")], "separatePassword": true})).unwrap();
    for _ in 0..2_000 {
        look(&mut a);
        if read() > 0 && !a.dav.secrets.is_reading() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert_eq!(read(), 1);
    // (So for a contacts server.)
    let before = *contacts.lock().unwrap();
    a.execute("account.davSet", json!({"id": id, "calendarHomes": [], "contactHomes": [format!("{HOME}/card/ada/")], "separatePassword": false}))
        .unwrap();
    look(&mut a);
    assert_eq!((before, *contacts.lock().unwrap()), (0, 1));
}

#[test]
fn nothing_starts_while_the_feature_is_off_or_without_a_host() {
    let (mut a, _) = app(false);
    let started = Arc::new(Mutex::new(0usize));
    let count = started.clone();
    a.services.dav = Some(Box::new(move |_| {
        *count.lock().unwrap() += 1;
        std::sync::mpsc::channel().1
    }));
    a.session.dav_enabled = false;
    a.dav_tick();
    assert_eq!(*started.lock().unwrap(), 0);
    a.session.dav_enabled = true;
    a.services.dav = None;
    a.dav_tick();
    assert_eq!(*started.lock().unwrap(), 0);
}

#[test]
fn a_job_that_ended_without_an_answer_is_trouble_not_a_hang() {
    let (mut a, _) = app(false);
    a.services.dav = Some(Box::new(|_| std::sync::mpsc::channel().1));
    a.dav_tick();
    a.dav_tick();
    assert!(a.session.mailbox.events.values().all(|e| e.origin.account == 0));
}

/// A job that answers with `problem` and counts the jobs started.
fn failing_job(a: &mut MailApp, problem: mailcraft_model::DavProblem) -> Arc<Mutex<Vec<std::collections::HashMap<String, String>>>> {
    let jobs: Arc<Mutex<Vec<std::collections::HashMap<String, String>>>> = Arc::default();
    let seen = jobs.clone();
    a.services.dav = Some(Box::new(move |job: DavJob| {
        seen.lock().unwrap().push(job.passwords.clone());
        let (send, receive) = std::sync::mpsc::channel();
        let download = DavDownload {
            account: job.ask.account,
            email: job.ask.email.clone(),
            server: job.ask.server.clone(),
            generation: job.ask.generation,
            problem,
            // (It refuses what it was sent.)
            refused: job.passwords.keys().cloned().collect(),
            ..Default::default()
        };
        send.send(DavDone { download }).unwrap();
        receive
    }));
    jobs
}

#[test]
fn a_password_the_server_refused_is_not_sent_again_until_the_owner_gives_another() {
    let (mut a, id) = app(false);
    a.passwords.insert(id, "mail".into());
    let jobs = failing_job(&mut a, mailcraft_model::DavProblem::WrongPassword);
    a.dav_passwords.insert((id, HOME.into()), "held".into());
    a.dav_tick();
    a.dav_tick();
    assert_eq!(jobs.lock().unwrap().len(), 1);
    assert!(a.dav_passwords.is_empty(), "what was refused is not held");
    // (The mail password is another one, and was not refused: it is tried, once.)
    a.dav.next = 0.0;
    a.dav.trouble.clear();
    a.dav_tick();
    a.dav_tick();
    assert_eq!(jobs.lock().unwrap().len(), 2);
    // Every back-off would send it again, and lock the account out: it isn't.
    for _ in 0..3 {
        a.dav.next = 0.0;
        a.dav.trouble.clear();
        a.dav_tick();
        a.dav_tick();
    }
    assert_eq!(jobs.lock().unwrap().len(), 2, "nothing was sent again");
    // The owner gives another: it goes.
    a.dav_passwords.insert((id, HOME.into()), "new".into());
    a.dav.next = 0.0;
    a.dav.trouble.clear();
    a.dav_tick();
    assert_eq!(jobs.lock().unwrap().len(), 3);
    assert_eq!(jobs.lock().unwrap()[2].get(HOME).map(String::as_str), Some("new"));
}

/// A read that needed a password waits its back-off only while there is none: given one, the mail
/// password too, the account is read at the next job. One the server refuses then is not sent again.
#[test]
fn a_password_typed_after_one_was_needed_ends_the_back_off() {
    let (mut a, id) = app(false);
    let jobs = failing_job(&mut a, mailcraft_model::DavProblem::NeedsPassword);
    let ticks = |a: &mut MailApp| {
        for _ in 0..3 {
            a.dav.next = 0.0;
            a.dav_tick();
            a.dav_tick();
        }
    };
    ticks(&mut a);
    assert_eq!(jobs.lock().unwrap().len(), 1, "it waits while there is no password");
    let jobs = failing_job(&mut a, mailcraft_model::DavProblem::WrongPassword);
    a.passwords.insert(id, "mail".into());
    ticks(&mut a);
    assert_eq!(jobs.lock().unwrap().len(), 1, "read at once, and not again");
    assert_eq!(jobs.lock().unwrap()[0].get(HOME).map(String::as_str), Some("mail"));
    // Nor does the same password end it when the server says again that it needs one.
    let (mut a, id) = app(false);
    a.passwords.insert(id, "mail".into());
    let jobs = failing_job(&mut a, mailcraft_model::DavProblem::NeedsPassword);
    ticks(&mut a);
    assert_eq!(jobs.lock().unwrap().len(), 1);
}

#[test]
fn a_password_of_their_own_given_or_taken_back_forgets_what_was_held() {
    let (mut a, id) = app(false);
    a.dav_tick();
    a.dav_passwords.insert((id, HOME.into()), "held".into());
    a.passwords.insert(id, "mail".into());
    a.dav_tick();
    assert!(!a.dav_passwords.is_empty(), "nothing changed");
    a.execute("account.davSet", json!({"id": id, "separatePassword": true})).unwrap();
    a.dav_tick();
    assert!(a.dav_passwords.is_empty(), "held for the shared password: not the one of their own");
    assert_eq!(a.dav_password(id, HOME), None, "and the mail password no longer goes");
    a.dav_passwords.insert((id, HOME.into()), "own".into());
    a.execute("account.davSet", json!({"id": id, "separatePassword": false})).unwrap();
    a.dav_tick();
    assert!(a.dav_passwords.is_empty());
    assert_eq!(a.dav_password(id, HOME).as_deref(), Some("mail"));
}

#[test]
fn a_server_that_refused_a_password_is_tried_again_after_hours_and_the_owner_is_told() {
    let (mut a, id) = app(false);
    a.passwords.insert(id, "mail".into());
    let jobs = failing_job(&mut a, mailcraft_model::DavProblem::WrongPassword);
    a.dav_tick();
    a.dav_tick();
    assert_eq!(jobs.lock().unwrap().len(), 1);
    let said = a.status_msg.as_ref().map(|(text, _)| text.clone()).unwrap_or_default();
    assert!(said.contains("calendar server") && !said.contains("dav.example.org"), "the owner is told, and nothing of the server: {said:?}");
    // Not at once, whatever the back-off.
    a.dav.next = 0.0;
    a.dav.trouble.clear();
    a.dav_tick();
    assert_eq!(jobs.lock().unwrap().len(), 1);
    // After hours, with the same password: once more.
    a.dav.refused.get_mut(&id).unwrap().1 = 0.0;
    a.dav.next = 0.0;
    a.dav_tick();
    assert_eq!(jobs.lock().unwrap().len(), 2);
}

#[test]
fn one_account_in_trouble_does_not_hold_up_another() {
    let (mut a, first) = app(false);
    let second =
        a.execute("account.add", json!({"email": "grace@example.org", "incoming": {"host": "imap2.example.org"}})).unwrap()["id"].as_u64().unwrap();
    a.execute("account.davSet", json!({"id": second, "calendarHomes": ["https://dav2.example.org/cal/grace/"]})).unwrap();
    let seen: Arc<Mutex<Vec<Id>>> = Arc::default();
    let log = seen.clone();
    a.services.dav = Some(Box::new(move |job: DavJob| {
        log.lock().unwrap().push(job.ask.account);
        let (send, receive) = std::sync::mpsc::channel();
        let problem = if job.ask.account == first { mailcraft_model::DavProblem::Unreachable } else { mailcraft_model::DavProblem::None };
        let download = DavDownload {
            account: job.ask.account,
            email: job.ask.email.clone(),
            server: job.ask.server.clone(),
            generation: job.ask.generation,
            problem,
            ..Default::default()
        };
        send.send(DavDone { download }).unwrap();
        receive
    }));
    for _ in 0..4 {
        a.dav.next = 0.0;
        a.dav_tick();
        a.dav_tick();
    }
    let order = seen.lock().unwrap().clone();
    assert_eq!(order[0], first);
    assert!(order[1..].iter().all(|id| *id == second), "the one that is unreachable waits alone, and takes none of the others' turns: {order:?}");
    assert_eq!(order.len(), 4);
}

/// What a server took is held as it was sent, not as it would be found now; but another the owner has
/// given since stays, and isn't replaced by the one the job went out with.
#[test]
fn what_is_held_is_the_password_that_was_sent_unless_the_owner_gave_another_since() {
    for since in [None, Some("changed")] {
        let (mut a, id) = app(false);
        a.dav_passwords.insert((id, HOME.into()), "own".into());
        a.services.dav = Some(Box::new(move |job: DavJob| {
            let (send, receive) = std::sync::mpsc::channel();
            let download = DavDownload {
                account: job.ask.account,
                email: job.ask.email.clone(),
                server: job.ask.server.clone(),
                signed_in: vec![HOME.into()],
                ..Default::default()
            };
            send.send(DavDone { download }).unwrap();
            receive
        }));
        a.dav_tick();
        // While the job was out, it was let go, or something else was put in its place.
        a.dav_passwords.clear();
        if let Some(since) = since {
            assert!(a.hold_dav_password(id, HOME, since));
        }
        a.dav_tick();
        assert_eq!(a.dav_passwords.get(&(id, HOME.to_string())).map(String::as_str), since.or(Some("own")));
    }
}

// ---- the invariants, held by design (round 5) -------------------------------------------------

fn say(a: &MailApp) -> String {
    a.status_msg.as_ref().map(|(text, _)| text.clone()).unwrap_or_default()
}

#[test]
fn i2_a_run_that_stopped_for_its_limits_is_not_trouble() {
    let (mut a, id) = app(false);
    a.passwords.insert(id, "mail".into());
    let _ = failing_job(&mut a, mailcraft_model::DavProblem::Limits);
    a.dav_tick();
    a.dav_tick();
    assert!(!a.dav.trouble.contains_key(&id), "no back-off: more is waiting, and it goes on at the next run");
}

#[test]
fn i5_the_owner_is_told_which_account_by_its_own_name_and_again_for_another_account() {
    let (mut a, first) = app(false);
    a.execute("account.edit", json!({"id": first, "name": "Work mail"})).unwrap();
    let second =
        a.execute("account.add", json!({"email": "grace@example.org", "incoming": {"host": "imap2.example.org"}})).unwrap()["id"].as_u64().unwrap();
    a.execute("account.edit", json!({"id": second, "name": "Home mail"})).unwrap();
    a.execute("account.davSet", json!({"id": second, "calendarHomes": ["https://dav2.example.org/cal/grace/"]})).unwrap();
    a.passwords.insert(first, "m1".into());
    a.passwords.insert(second, "m2".into());
    let _ = failing_job(&mut a, mailcraft_model::DavProblem::WrongPassword);
    a.dav_tick();
    a.dav_tick();
    let said = say(&a);
    assert!(said.contains("Work mail") && !said.contains("example.org"), "{said:?}");
    a.status_msg = None;
    a.dav.next = 0.0;
    a.dav_tick();
    a.dav_tick();
    let said = say(&a);
    assert!(said.contains("Home mail") && !said.contains("example.org"), "the same kind of trouble, for another account: {said:?}");
}

#[test]
fn i5_a_refusal_is_forgotten_when_the_user_name_is_put_right() {
    let (mut a, id) = app(false);
    a.passwords.insert(id, "mail".into());
    let jobs = failing_job(&mut a, mailcraft_model::DavProblem::WrongPassword);
    a.dav_tick();
    a.dav_tick();
    assert_eq!(jobs.lock().unwrap().len(), 1);
    a.execute("account.davSet", json!({"id": id, "username": "ada.lovelace"})).unwrap();
    a.dav.next = 0.0;
    a.dav.trouble.clear();
    a.dav_tick();
    assert_eq!(jobs.lock().unwrap().len(), 2, "the same password under another name is another try");
}

#[test]
fn r_a_job_whose_thread_died_is_trouble_and_waits_its_back_off() {
    let (mut a, id) = app(false);
    a.passwords.insert(id, "mail".into());
    a.services.dav = Some(Box::new(|_| std::sync::mpsc::channel().1));
    a.dav_tick();
    a.dav_tick();
    assert!(a.dav.trouble.contains_key(&id), "not tried again every minute");
}

/// The same after the account's servers were changed in the session: nothing in the stand-in for its
/// answer says it was asked under other settings. And one changed while the job was out still does.
#[test]
fn a_job_whose_thread_died_waits_its_back_off_after_the_servers_were_changed() {
    let (mut a, id) = app(false);
    a.passwords.insert(id, "mail".into());
    a.execute("account.davSet", json!({"id": id, "calendarHomes": [format!("{HOME}/cal/other/")]})).unwrap();
    a.execute("account.davSet", json!({"id": id, "calendarHomes": [format!("{HOME}/cal/ada/")]})).unwrap();
    assert_ne!(a.session.dav_generation.get(&id).copied().unwrap_or(0), 0);
    let starts: Arc<Mutex<u32>> = Arc::default();
    let seen = starts.clone();
    a.services.dav = Some(Box::new(move |_| {
        *seen.lock().unwrap() += 1;
        std::sync::mpsc::channel().1
    }));
    for _ in 0..6 {
        a.dav.next = 0.0;
        a.dav_tick();
    }
    assert_eq!(*starts.lock().unwrap(), 1, "asked once, then its back-off");
    assert_eq!(a.dav.trouble.get(&id).map(|(failing, _)| *failing), Some(1));
    assert_eq!(a.dav_trouble(id), Some(mailcraft_model::DavProblem::Unreachable), "File › Info says it");
    // Asked again after the back-off, and the servers put away and set again while it is out.
    a.dav.trouble.clear();
    a.dav.next = 0.0;
    a.dav_tick();
    assert_eq!(*starts.lock().unwrap(), 2);
    a.execute("account.davOff", json!({"id": id})).unwrap();
    a.execute("account.davSet", json!({"id": id, "calendarHomes": [format!("{HOME}/cal/ada/")]})).unwrap();
    a.dav_tick();
    assert!(!a.dav.trouble.contains_key(&id), "it says nothing of the account as it is now");
}

#[test]
fn no_job_starts_while_the_credential_store_is_still_being_read() {
    // The first job of a session came before the store's answer, ended in `NeedsPassword` and
    // told the owner so, for a password that was remembered all along (#209).
    let (mut a, id) = app(false);
    a.ui.remember_sign_in = true;
    let jobs = failing_job(&mut a, mailcraft_model::DavProblem::None);
    let (send, receive) = std::sync::mpsc::channel();
    a.secret_read = Some((a.session.openings(), receive));
    a.dav_tick();
    assert!(jobs.lock().unwrap().is_empty(), "it waits for the answer");
    let key = MailApp::secret_key("password", a.session.mailbox.account(id).unwrap());
    let answers = vec![(key, Some("mail".to_string()))];
    send.send(crate::secret_read::SecretRead { answers, moved: Vec::new(), migrated: false, trouble: None }).unwrap();
    a.poll_secret_read();
    a.dav_tick();
    let jobs = jobs.lock().unwrap();
    assert_eq!(jobs.len(), 1);
    assert_eq!(jobs[0].get(HOME).map(String::as_str), Some("mail"), "with the remembered password");
}

// ---- found in review, round 6 ------------------------------------------------------------------

#[test]
fn r6_a_job_out_while_the_server_was_put_away_and_set_again_is_not_taken_in() {
    let (mut a, id) = app(false);
    a.passwords.insert(id, "mail".into());
    let _ = failing_job(&mut a, mailcraft_model::DavProblem::Unreachable);
    a.dav_tick();
    // While the job is out: off, and on again with the same settings.
    a.execute("account.davOff", json!({"id": id})).unwrap();
    a.execute("account.davSet", json!({"id": id, "calendarHomes": [format!("{HOME}/cal/ada/")]})).unwrap();
    a.dav_tick();
    assert!(!a.dav.trouble.contains_key(&id), "its answer says nothing of the account as it is now");
    assert!(say(&a).is_empty());
}

#[test]
fn r6_an_account_that_is_full_is_said_once_while_it_stays_so_and_neither_it_nor_errors_hold_the_account_up() {
    let (mut a, id) = app(false);
    a.passwords.insert(id, "mail".into());
    let run = |a: &mut MailApp, problem: mailcraft_model::DavProblem| {
        a.status_msg = None;
        let _ = failing_job(a, problem);
        a.dav.next = 0.0;
        a.dav_tick();
        a.dav_tick();
        assert!(!a.dav.trouble.contains_key(&id), "{problem:?}: the next run comes at the usual time");
        say(a)
    };
    use mailcraft_model::DavProblem as P;
    assert!(run(&mut a, P::Full).contains("as much"));
    assert!(run(&mut a, P::Full).is_empty(), "said once while every run finds it so");
    assert!(run(&mut a, P::None).is_empty());
    assert!(run(&mut a, P::Full).contains("as much"), "full again after a run that wasn't");
    // Put away and set again: said again.
    a.execute("account.davOff", json!({"id": id})).unwrap();
    a.execute("account.davSet", json!({"id": id, "calendarHomes": [format!("{HOME}/cal/ada/")]})).unwrap();
    assert!(run(&mut a, P::Full).contains("as much"));
    assert!(run(&mut a, P::ServerErrors).contains("errors"));
    assert!(run(&mut a, P::ServerErrors).is_empty(), "said once");
}

/// A job whose answer, `problem` and the origins that took their password, waits until the test
/// lets it go; and the passwords each job was given.
fn held_job(a: &mut MailApp, problem: mailcraft_model::DavProblem, took: &[&str]) -> (Jobs, std::sync::mpsc::Sender<()>) {
    type Answer = (std::sync::mpsc::Sender<DavDone>, DavDownload);
    let jobs: Jobs = Arc::default();
    let seen = jobs.clone();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let waiting: Arc<Mutex<Vec<Answer>>> = Arc::default();
    let took: Vec<String> = took.iter().map(|o| o.to_string()).collect();
    let answers = waiting.clone();
    std::thread::spawn(move || {
        while wait.recv().is_ok() {
            for (send, download) in answers.lock().unwrap().drain(..) {
                let _ = send.send(DavDone { download });
            }
        }
    });
    a.services.dav = Some(Box::new(move |job: DavJob| {
        seen.lock().unwrap().push(job.passwords.clone());
        let (send, receive) = std::sync::mpsc::channel();
        let download = DavDownload {
            account: job.ask.account,
            email: job.ask.email.clone(),
            server: job.ask.server.clone(),
            generation: job.ask.generation,
            contacts: job.ask.contacts,
            problem,
            signed_in: took.clone(),
            refused: job.passwords.keys().filter(|origin| !took.contains(origin)).cloned().collect(),
            ..Default::default()
        };
        waiting.lock().unwrap().push((send, download));
        receive
    }));
    (jobs, go)
}

type Jobs = Arc<Mutex<Vec<std::collections::HashMap<String, String>>>>;

/// Tick until the refusal of the job let go has been taken in.
fn until_taken_in(a: &mut MailApp, id: Id) {
    for _ in 0..2_000 {
        a.dav_tick();
        if a.dav.refused.contains_key(&id) || a.dav.contacts.refused.contains_key(&id) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    panic!("the refusal was never taken in");
}

/// A password given while the job was out with another, which was refused, stays and is tried at the
/// next turn: the back-off and what is said are the old one's, and that one isn't sent again.
#[test]
fn a_password_given_while_the_refused_job_was_out_is_kept_and_tried_next() {
    for contacts in [false, true] {
        let (mut a, id) = app(true);
        if contacts {
            a.execute("account.davSet", json!({"id": id, "calendarHomes": [], "contactHomes": [format!("{HOME}/card/ada/")]})).unwrap();
        }
        let (jobs, go) = held_job(&mut a, mailcraft_model::DavProblem::WrongPassword, &[]);
        a.dav_passwords.insert((id, HOME.into()), "old".into());
        a.dav_tick();
        assert_eq!(jobs.lock().unwrap().len(), 1, "the job is out with the old password");
        // The owner gives another before its answer comes.
        assert!(a.hold_dav_password(id, HOME, "new"));
        go.send(()).unwrap();
        until_taken_in(&mut a, id);
        assert_eq!(a.dav_password(id, HOME).as_deref(), Some("new"), "what was refused was the old one, not this");
        assert!(a.dav.shown.is_empty() && a.dav.contacts.shown.is_empty(), "{contacts}: nothing is said of the new one");
        a.dav.next = 0.0;
        a.dav_tick();
        let sent: Vec<_> = jobs.lock().unwrap().iter().map(|job| job[HOME].clone()).collect();
        assert_eq!(sent, ["old", "new"], "{contacts}");
    }
}

/// While a job is out the window still wakes now and then: a job whose thread died says nothing.
#[test]
fn a_window_whose_job_is_out_is_woken_to_look_after_it() {
    let (mut a, _) = app(false);
    let (jobs, _go) = held_job(&mut a, mailcraft_model::DavProblem::None, &[]);
    a.dav_tick();
    assert_eq!(jobs.lock().unwrap().len(), 1);
    assert_eq!(a.dav_due_in(), Some(std::time::Duration::from_secs(60)));
}

/// A server that took the password first and refused it later in the same run refused it.
#[test]
fn a_password_taken_and_then_refused_is_not_held() {
    let (mut a, id) = app(true);
    a.services.dav = Some(Box::new(|job: DavJob| {
        let (send, receive) = std::sync::mpsc::channel();
        let download = DavDownload {
            account: job.ask.account,
            email: job.ask.email.clone(),
            server: job.ask.server.clone(),
            generation: job.ask.generation,
            problem: mailcraft_model::DavProblem::WrongPassword,
            signed_in: vec![HOME.into()],
            refused: vec![HOME.into()],
            ..Default::default()
        };
        send.send(DavDone { download }).unwrap();
        receive
    }));
    a.dav_passwords.insert((id, HOME.into()), "once".into());
    a.dav_tick();
    a.dav_tick();
    assert!(a.dav.refused.contains_key(&id));
    assert_eq!(a.dav_password(id, HOME), None);
}

#[test]
fn a_server_that_took_its_password_keeps_it_when_another_refuses() {
    let (mut a, id) = app(true);
    a.execute("account.davSet", json!({"id": id, "contactHomes": [format!("{OTHER}/card/ada/")]})).unwrap();
    let (_, go) = held_job(&mut a, mailcraft_model::DavProblem::WrongPassword, &[HOME]);
    a.dav_passwords.insert((id, HOME.into()), "calendars".into());
    a.dav_passwords.insert((id, OTHER.into()), "contacts".into());
    a.dav_tick();
    go.send(()).unwrap();
    until_taken_in(&mut a, id);
    assert_eq!(a.dav_password(id, HOME).as_deref(), Some("calendars"), "taken, and still held");
    assert_eq!(a.dav_password(id, OTHER), None, "refused: not held");
}

/// #2689: an address with no calendars is said once, in the status bar too, and is asked again at
/// growing intervals; another address set by a command is read at once, and a good run ends it.
#[test]
fn an_address_without_calendars_is_said_once_and_backs_off_until_it_is_changed_or_works() {
    use mailcraft_model::DavProblem as P;
    let (mut a, id) = app(false);
    a.passwords.insert(id, "mail".into());
    let run = |a: &mut MailApp, problem: P| {
        a.status_msg = None;
        let jobs = failing_job(a, problem);
        a.dav.next = 0.0;
        a.dav_tick();
        a.dav_tick();
        (jobs.lock().unwrap().len(), say(a))
    };
    let (jobs, said) = run(&mut a, P::NotCalendarServer);
    assert_eq!(jobs, 1);
    assert!(said.contains("No calendars were found") && !said.contains("dav.example.org"), "{said:?}");
    assert_eq!(run(&mut a, P::NotCalendarServer), (0, String::new()), "in its back-off");
    let first = a.dav.trouble[&id];
    a.dav.trouble.insert(id, (first.0, 0.0));
    assert_eq!(run(&mut a, P::NotCalendarServer), (1, String::new()), "said once");
    let second = a.dav.trouble[&id];
    assert!(second.0 == 2 && second.1 > first.1 + 30_000.0, "a longer wait: {first:?} {second:?}");
    // Put right by the command, not the window: no wait, and nothing is said of the old address.
    a.execute("account.davSet", json!({"id": id, "calendarHomes": [format!("{HOME}/calendars/ada/")]})).unwrap();
    let (jobs, said) = run(&mut a, P::None);
    assert_eq!((jobs, said.as_str()), (1, ""));
    assert!(!a.dav.trouble.contains_key(&id) && a.dav_trouble(id).is_none());
}

/// The back-off goes with the settings it was for; that a password was refused stays said, and
/// the password unsent, when the same settings come back.
#[test]
fn a_refused_password_stays_refused_when_the_same_server_is_set_again() {
    let (mut a, id) = app(false);
    a.passwords.insert(id, "mail".into());
    let jobs = failing_job(&mut a, mailcraft_model::DavProblem::WrongPassword);
    a.dav_tick();
    a.dav_tick();
    a.execute("account.davOff", json!({"id": id})).unwrap();
    a.execute("account.davSet", json!({"id": id, "calendarHomes": [format!("{HOME}/cal/ada/")]})).unwrap();
    a.dav.next = 0.0;
    a.dav_tick();
    a.dav_tick();
    assert_eq!(jobs.lock().unwrap().len(), 1);
    assert_eq!(a.dav_trouble(id), Some(mailcraft_model::DavProblem::WrongPassword));
}

/// A change of whose password it is, by command alone, ends the wait too: it is no other server, but
/// the mail password may now go where one of the servers' own was missing.
#[test]
fn the_wait_for_a_password_ends_when_the_servers_take_the_mail_password() {
    let (mut a, id) = app(true);
    a.passwords.insert(id, "mail".into());
    let _ = failing_job(&mut a, mailcraft_model::DavProblem::NeedsPassword);
    a.dav_tick();
    a.dav_tick();
    assert!(a.dav.trouble.contains_key(&id));
    a.execute("account.davSet", json!({"id": id, "separatePassword": false})).unwrap();
    let jobs = failing_job(&mut a, mailcraft_model::DavProblem::None);
    a.dav.next = 0.0;
    a.dav_tick();
    a.dav_tick();
    let given = jobs.lock().unwrap().iter().map(|passwords| passwords.get(HOME).cloned()).collect::<Vec<_>>();
    assert_eq!(given, [Some("mail".to_string())]);
    assert!(a.dav_trouble(id).is_none());
}

/// While one account's calendars still arrive, the turns in between are that account's: another
/// is asked no more often than without it, all being well, full or failing.
#[test]
fn an_account_that_still_arrives_does_not_hurry_another() {
    use mailcraft_model::DavProblem;
    for other in [DavProblem::None, DavProblem::Full, DavProblem::ServerErrors, DavProblem::Limits] {
        let (mut a, first) = app(false);
        let second =
            a.execute("account.add", json!({"email": "bo@example.org", "incoming": {"host": "imap.example.org"}})).unwrap()["id"].as_u64().unwrap();
        a.execute("account.davSet", json!({"id": second, "calendarHomes": [format!("{HOME}/cal/bo/")]})).unwrap();
        let asked: Arc<Mutex<Vec<Id>>> = Arc::default();
        let seen = asked.clone();
        a.services.dav = Some(Box::new(move |job: DavJob| {
            seen.lock().unwrap().push(job.ask.account);
            let (send, receive) = std::sync::mpsc::channel();
            let mut download = DavDownload {
                account: job.ask.account,
                email: job.ask.email.clone(),
                server: job.ask.server.clone(),
                generation: job.ask.generation,
                problem: other,
                ..Default::default()
            };
            if job.ask.account == first {
                let collection = format!("{HOME}/cal/ada/work/");
                let change = DavChange { href: format!("{collection}a.ics"), gone: true, ..Default::default() };
                download.problem = DavProblem::Limits;
                download.collections = vec![DavRead { href: collection, state: DavReadState::Read, changes: vec![change], ..Default::default() }];
            }
            send.send(DavDone { download }).unwrap();
            receive
        }));
        // (The first two turns are the two accounts' in their turn.)
        for _ in 0..2 {
            a.dav.next = 0.0;
            a.dav_tick();
            a.dav_tick();
        }
        let turns = |a: &mut MailApp, asked: &Mutex<Vec<Id>>| {
            asked.lock().unwrap().clear();
            for _ in 0..6 {
                assert!(a.dav.next < crate::now_ms() + 10_000.0, "{other:?}: there is more");
                a.dav.next = crate::now_ms() - 1.0;
                a.dav_tick();
                a.dav_tick();
            }
            asked.lock().unwrap().clone()
        };
        assert_eq!(turns(&mut a, &asked), [first; 6], "{other:?}");
        // Its own turn comes all the same.
        a.dav.turn = crate::now_ms() - 1.0;
        assert_eq!(turns(&mut a, &asked), [second, first, first, first, first, first], "{other:?}");
    }
}

fn app_with_push(writes: bool) -> (MailApp, Id, Id) {
    let mut session = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0);
    session.switch_dav(Some(if writes { "1" } else { "0" }));
    let mut a = MailApp::new(session, Services::default());
    a.autosave = false;
    let id = a.execute("account.add", json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}})).unwrap()["id"].as_u64().unwrap();
    let cal_href = format!("{HOME}/cal/ada/work/");
    a.execute("account.davSet", json!({"id": id, "calendarHomes": [format!("{HOME}/cal/ada/")], "separatePassword": false})).unwrap();
    a.session.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().collections.push(DavCollectionState {
        href: cal_href.clone(),
        contacts: false,
        read_only: false,
        ..Default::default()
    });
    let cal_id = 900;
    a.session.mailbox.calendars.push(Calendar {
        id: cal_id,
        name: "Work".into(),
        origin: Origin { account: id, id: cal_href, ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    a.passwords.insert(id, "mail".into());
    (a, id, cal_id)
}

#[test]
fn dav_push_uploads_changes_and_applies_uploaded_result() {
    let (mut a, id, cal_id) = app_with_push(true);
    let ev_id =
        a.execute("calendar.new", json!({"calendar": cal_id, "title": "Standup", "start": "2026-12-01T10:00"})).unwrap()["id"].as_u64().unwrap();
    assert!(!a.session.mailbox.event_changes.is_empty());

    let seen: Arc<Mutex<Vec<(usize, Vec<String>)>>> = Arc::default();
    let seen_clone = seen.clone();
    a.services.dav_push = Some(Box::new(move |job: DavPushJob| {
        seen_clone.lock().unwrap().push((job.upload.ops.len(), job.passwords.keys().cloned().collect()));
        let (send, receive) = std::sync::mpsc::channel();
        let items = job
            .upload
            .ops
            .iter()
            .map(|op| DavUploadedItem { id: op.id, href: op.href.clone(), new_etag: "\"2\"".into(), ..Default::default() })
            .collect();
        let uploaded = DavUploaded {
            account: job.upload.account,
            email: job.upload.email.clone(),
            server: job.upload.server.clone(),
            generation: job.upload.generation,
            items,
            signed_in: vec![HOME.into()],
            ..Default::default()
        };
        send.send(DavPushDone { uploaded }).unwrap();
        receive
    }));

    // First tick starts the push job; second tick takes in the completed answer.
    a.dav_tick();
    a.dav_tick();

    let recorded = seen.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].0, 1);
    assert_eq!(recorded[0].1, vec![HOME.to_string()]);
    assert!(a.session.mailbox.event_changes.is_empty(), "uploaded change must be cleared");
    assert_eq!(a.session.mailbox.event(ev_id).unwrap().origin.change_key, "\"2\"");
    assert!(a.dav_trouble(id).is_none());
}

#[test]
fn dav_push_sets_backoff_and_trouble_on_certificate_problem() {
    let (mut a, id, cal_id) = app_with_push(true);
    a.execute("calendar.new", json!({"calendar": cal_id, "title": "Standup", "start": "2026-12-01T10:00"})).unwrap();

    a.services.dav_push = Some(Box::new(move |job: DavPushJob| {
        let (send, receive) = std::sync::mpsc::channel();
        let uploaded = DavUploaded {
            account: job.upload.account,
            email: job.upload.email.clone(),
            server: job.upload.server.clone(),
            generation: job.upload.generation,
            problem: DavProblem::Certificate,
            ..Default::default()
        };
        send.send(DavPushDone { uploaded }).unwrap();
        receive
    }));

    a.dav_tick();
    a.dav_tick();

    assert_eq!(a.dav_trouble(id), Some(DavProblem::Certificate));
    assert!(a.dav.trouble.contains_key(&id));
}

#[test]
fn dav_push_rotates_accounts_so_a_500_does_not_starve_other_accounts() {
    let (mut a, first, cal_first) = app_with_push(true);
    let second =
        a.execute("account.add", json!({"email": "bob@example.org", "incoming": {"host": "imap.example.org"}})).unwrap()["id"].as_u64().unwrap();
    let cal_href_second = format!("{OTHER}/cal/bob/work/");
    a.execute("account.davSet", json!({"id": second, "calendarHomes": [format!("{OTHER}/cal/bob/")], "separatePassword": false})).unwrap();
    a.session.mailbox.account_mut(second).unwrap().dav.as_mut().unwrap().collections.push(DavCollectionState {
        href: cal_href_second.clone(),
        contacts: false,
        read_only: false,
        ..Default::default()
    });
    let cal_second = 901;
    a.session.mailbox.calendars.push(Calendar {
        id: cal_second,
        name: "Bob".into(),
        origin: Origin { account: second, id: cal_href_second, ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    a.passwords.insert(second, "mail".into());

    a.execute("calendar.new", json!({"calendar": cal_first, "title": "First", "start": "2026-12-01T10:00"})).unwrap();
    a.execute("calendar.new", json!({"calendar": cal_second, "title": "Second", "start": "2026-12-01T11:00"})).unwrap();

    let pushed: Arc<Mutex<Vec<Id>>> = Arc::default();
    let pushed_clone = pushed.clone();
    a.services.dav_push = Some(Box::new(move |job: DavPushJob| {
        pushed_clone.lock().unwrap().push(job.upload.account);
        let (send, receive) = std::sync::mpsc::channel();
        let uploaded = if job.upload.account == first {
            DavUploaded {
                account: job.upload.account,
                email: job.upload.email.clone(),
                server: job.upload.server.clone(),
                generation: job.upload.generation,
                problem: DavProblem::ServerErrors,
                ..Default::default()
            }
        } else {
            let items = job
                .upload
                .ops
                .iter()
                .map(|op| DavUploadedItem { id: op.id, href: op.href.clone(), new_etag: "\"2\"".into(), ..Default::default() })
                .collect();
            DavUploaded {
                account: job.upload.account,
                email: job.upload.email.clone(),
                server: job.upload.server.clone(),
                generation: job.upload.generation,
                items,
                ..Default::default()
            }
        };
        send.send(DavPushDone { uploaded }).unwrap();
        receive
    }));

    // Run two push cycles: first account hits 500, second account must get the next push turn.
    for _ in 0..4 {
        a.dav.next = 0.0;
        a.dav_tick();
    }

    let order = pushed.lock().unwrap().clone();
    assert_eq!(order, vec![first, second]);
}

#[test]
fn dav_push_reports_server_errors_when_uploaded_items_fail_under_none_problem() {
    let (mut a, id, cal_id) = app_with_push(true);
    a.execute("calendar.new", json!({"calendar": cal_id, "title": "Standup", "start": "2026-12-01T10:00"})).unwrap();

    a.services.dav_push = Some(Box::new(move |job: DavPushJob| {
        let (send, receive) = std::sync::mpsc::channel();
        let items = job
            .upload
            .ops
            .iter()
            .map(|op| DavUploadedItem { id: op.id, href: op.href.clone(), problem: DavProblem::ServerErrors, ..Default::default() })
            .collect();
        let uploaded = DavUploaded {
            account: job.upload.account,
            email: job.upload.email.clone(),
            server: job.upload.server.clone(),
            generation: job.upload.generation,
            problem: DavProblem::None,
            items,
            ..Default::default()
        };
        send.send(DavPushDone { uploaded }).unwrap();
        receive
    }));

    a.dav_tick();
    a.dav_tick();

    assert_eq!(a.dav_trouble(id), Some(DavProblem::ServerErrors));
    assert_eq!(a.dav.shown.get(&id), Some(&DavProblem::ServerErrors));
}

#[test]
fn dav_push_reconciles_upload_when_password_source_changed_without_holding_old_credentials() {
    let (mut a, id, cal_id) = app_with_push(true);
    a.session.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().separate_password = true;
    a.dav_passwords.insert((id, HOME.into()), "dav-pw".into());
    a.execute("calendar.new", json!({"calendar": cal_id, "title": "Standup", "start": "2026-12-01T10:00"})).unwrap();

    let (send, receive) = std::sync::mpsc::channel();
    let receive = std::sync::Mutex::new(Some(receive));
    let seen_job = std::sync::Arc::new(std::sync::Mutex::new(None));
    let seen_job_c = seen_job.clone();
    a.services.dav_push = Some(Box::new(move |job: DavPushJob| {
        *seen_job_c.lock().unwrap() = Some(job);
        receive.lock().unwrap().take().unwrap()
    }));

    a.dav_tick();
    let job = seen_job.lock().unwrap().take().expect("push started");
    assert_eq!(job.passwords.get(HOME).map(String::as_str), Some("dav-pw"), "push must use separate DAV password");

    // Flip password source from separate to mail password while push is in flight.
    a.session.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().separate_password = false;
    a.note_dav_own_password(id);

    let items = job
        .upload
        .ops
        .iter()
        .map(|op| DavUploadedItem { id: op.id, href: op.href.clone(), new_etag: "\"2\"".into(), ..Default::default() })
        .collect();
    send.send(DavPushDone {
        uploaded: DavUploaded {
            account: job.upload.account,
            email: job.upload.email,
            server: job.upload.server,
            generation: job.upload.generation,
            signed_in: vec![HOME.into()],
            items,
            ..Default::default()
        },
    })
    .unwrap();

    a.dav_tick();

    let pending = a.session.run("sync.davChanges", &json!({"account": id})).unwrap();
    assert!(
        pending.get("upload").and_then(|u| u.get("ops")).and_then(|o| o.as_array()).is_none_or(|ops| ops.is_empty()),
        "upload must be reconciled with engine: {pending}"
    );
    assert!(a.dav_passwords.is_empty(), "old password source must not be held after source change");
}

#[test]
fn settle_dav_outcome_marks_only_paths_whose_homes_use_refused_origin() {
    let (mut a, id, _) = app_with_push(true);
    let cal_origin = "https://cal.example.org";
    let card_origin = "https://card.example.org";
    {
        let dav = a.session.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap();
        dav.calendar_homes = vec![format!("{cal_origin}/cal/")];
        dav.contact_homes = vec![format!("{card_origin}/card/")];
    }
    let identity = a.dav_identity(id);
    let sent = std::collections::HashMap::from([(card_origin.to_string(), ("bad".to_string(), false))]);

    a.settle_dav_outcome(id, 0, false, false, DavProblem::WrongPassword, 0.0, &[], &[card_origin.to_string()], &sent, &identity);

    assert!(!a.dav.refused.contains_key(&id), "calendar path does not use refusing origin");
    assert!(a.dav.contacts.refused.contains_key(&id), "contacts path uses refusing origin");

    a.dav.refused.clear();
    a.dav.contacts.refused.clear();
    a.session.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().contact_homes = vec![format!("{cal_origin}/card/")];
    a.settle_dav_outcome(id, 0, false, false, DavProblem::WrongPassword, 0.0, &[], &[cal_origin.to_string()], &sent, &identity);

    assert!(a.dav.refused.contains_key(&id));
    assert!(a.dav.contacts.refused.contains_key(&id));
}

#[test]
fn contacts_refused_blocks_carddav_push_and_unified_pull_while_calendar_stays_eligible() {
    let (mut a, id, cal_id) = app_with_push(true);
    let cal_origin = "https://cal.example.org";
    let card_origin = "https://card.example.org";
    let cal_href = format!("{cal_origin}/cal/ada/work/");
    let card_href = format!("{card_origin}/card/ada/book/");
    {
        let dav = a.session.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap();
        dav.calendar_homes = vec![format!("{cal_origin}/cal/ada/")];
        dav.contact_homes = vec![format!("{card_origin}/card/ada/")];
        dav.collections = vec![
            DavCollectionState { href: cal_href.clone(), contacts: false, read_only: false, ..Default::default() },
            DavCollectionState { href: card_href.clone(), contacts: true, read_only: false, ..Default::default() },
        ];
    }
    a.session.mailbox.calendars.retain(|c| c.id != cal_id);
    a.session.mailbox.calendars.push(Calendar {
        id: cal_id,
        name: "Work".into(),
        origin: Origin { account: id, id: cal_href.clone(), ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    let folder_id = 901;
    a.session.mailbox.contact_folders.push(mailcraft_model::contact_sync::ContactFolder {
        id: folder_id,
        account: id,
        name: "Contacts".into(),
        remote: card_href.clone(),
        writable: true,
        ..Default::default()
    });
    a.execute("calendar.new", json!({"calendar": cal_id, "title": "Standup", "start": "2026-12-01T10:00"})).unwrap();
    a.execute("people.new", json!({"name": "Carol", "emails": ["carol@example.org"], "folder": folder_id})).unwrap();

    // Refuse only the CardDAV origin.
    let identity = a.dav_identity(id);
    let sent = a.dav_passwords_of(id);
    a.settle_dav_outcome(id, 0, false, false, DavProblem::WrongPassword, 0.0, &[], &[card_origin.to_string()], &sent, &identity);
    let card_mark = *a.dav.contacts.refused.get(&id).expect("contacts path refused");
    assert!(!a.dav.refused.contains_key(&id), "calendar path must not be refused");
    assert!(!a.dav.trouble.contains_key(&id), "calendar path must not be backed off");

    // 1. Push starts only for the healthy calendar op and never sends CardDAV credentials.
    let push_jobs: Arc<Mutex<Vec<DavPushJob>>> = Arc::default();
    let push_jobs_c = push_jobs.clone();
    let (push_tx, push_rx) = std::sync::mpsc::channel();
    let push_rx = Mutex::new(Some(push_rx));
    a.services.dav_push = Some(Box::new(move |job: DavPushJob| {
        push_jobs_c.lock().unwrap().push(job);
        push_rx.lock().unwrap().take().unwrap()
    }));
    a.dav_tick();
    let push_job = push_jobs.lock().unwrap().pop().expect("healthy calendar push started");
    assert_eq!(push_job.upload.ops.len(), 1);
    assert!(!push_job.upload.ops[0].contacts);
    assert_eq!(push_job.passwords.keys().cloned().collect::<Vec<_>>(), vec![cal_origin.to_string()]);

    let items = push_job
        .upload
        .ops
        .iter()
        .map(|op| DavUploadedItem { id: op.id, href: op.href.clone(), new_etag: "\"2\"".into(), ..Default::default() })
        .collect();
    push_tx
        .send(DavPushDone {
            uploaded: DavUploaded {
                account: id,
                email: push_job.upload.email,
                server: push_job.upload.server,
                generation: push_job.upload.generation,
                signed_in: vec![cal_origin.into()],
                items,
                ..Default::default()
            },
        })
        .unwrap();
    a.dav_tick();

    // 2. With only the CardDAV contact change left, push is withheld.
    let push_started_again = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let push_started_c = push_started_again.clone();
    a.services.dav_push = Some(Box::new(move |_job: DavPushJob| {
        push_started_c.store(true, std::sync::atomic::Ordering::SeqCst);
        let (_tx, rx) = std::sync::mpsc::channel();
        rx
    }));
    a.dav.next = 0.0;
    a.dav.push_last = false;
    a.dav_tick();
    assert!(!push_started_again.load(std::sync::atomic::Ordering::SeqCst), "CardDAV-only push must be withheld while refused");

    // 3. Unified pull runs only for calendar, without contact_homes, contact collections, or CardDAV credentials.
    let pull_jobs: Arc<Mutex<Vec<DavJob>>> = Arc::default();
    let pull_jobs_c = pull_jobs.clone();
    let (pull_tx, pull_rx) = std::sync::mpsc::channel();
    let pull_rx = Mutex::new(Some(pull_rx));
    a.services.dav = Some(Box::new(move |job: DavJob| {
        pull_jobs_c.lock().unwrap().push(job);
        pull_rx.lock().unwrap().take().unwrap()
    }));
    a.dav.next = 0.0;
    a.dav.push_last = true;
    a.dav.contacts.last = true;
    a.dav_tick();
    let pull_job = pull_jobs.lock().unwrap().pop().expect("healthy calendar unified pull started");
    assert!(!pull_job.ask.contacts);
    assert_eq!(pull_job.ask.homes, vec![format!("{cal_origin}/cal/ada/")]);
    assert!(pull_job.ask.contact_homes.is_empty(), "contact_homes must be stripped while CardDAV is refused");
    assert!(pull_job.ask.collections.iter().all(|c| !c.contacts), "contact collections must be stripped while CardDAV is refused");
    assert_eq!(pull_job.passwords.keys().cloned().collect::<Vec<_>>(), vec![cal_origin.to_string()]);

    // 4. Calendar refusal does not overwrite contacts.refused, and remains active.
    pull_tx
        .send(DavDone {
            download: DavDownload {
                account: id,
                email: pull_job.ask.email,
                server: pull_job.ask.server,
                generation: pull_job.ask.generation,
                problem: DavProblem::WrongPassword,
                refused: vec![cal_origin.into()],
                ..Default::default()
            },
        })
        .unwrap();
    a.dav_tick();
    assert!(a.dav.refused.contains_key(&id));
    assert_eq!(a.dav.contacts.refused.get(&id).copied(), Some(card_mark), "calendar refusal must not overwrite contacts.refused");
    assert!(a.dav_still_refused(id, a.dav.refused.get(&id).copied(), crate::now_ms()));

    // 5. Once CardDAV refusal expires (and calendar refusal is cleared), CardDAV push resumes with credentials.
    a.dav.refused.clear();
    a.dav.trouble.clear();
    a.dav.contacts.refused.get_mut(&id).unwrap().1 = 0.0;
    let resumed_push: Arc<Mutex<Vec<DavPushJob>>> = Arc::default();
    let resumed_push_c = resumed_push.clone();
    a.services.dav_push = Some(Box::new(move |job: DavPushJob| {
        resumed_push_c.lock().unwrap().push(job);
        let (_tx, rx) = std::sync::mpsc::channel();
        rx
    }));
    a.dav.next = 0.0;
    a.dav.push_last = false;
    a.dav_tick();
    let resumed = resumed_push.lock().unwrap().pop().expect("CardDAV push resumes after refusal expires");
    assert!(resumed.upload.ops.iter().any(|op| op.contacts));
    assert!(resumed.passwords.contains_key(card_origin));
}

#[test]
fn filtered_push_releases_in_flight_state_for_dropped_contact_ops() {
    let (mut a, id, cal_id) = app_with_push(true);
    let cal_origin = "https://cal.example.org";
    let card_origin = "https://card.example.org";
    let cal_href = format!("{cal_origin}/cal/ada/work/");
    let card_href = format!("{card_origin}/card/ada/book/");
    {
        let dav = a.session.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap();
        dav.calendar_homes = vec![format!("{cal_origin}/cal/ada/")];
        dav.contact_homes = vec![format!("{card_origin}/card/ada/")];
        dav.collections = vec![
            DavCollectionState { href: cal_href.clone(), contacts: false, read_only: false, ..Default::default() },
            DavCollectionState { href: card_href.clone(), contacts: true, read_only: false, ..Default::default() },
        ];
    }
    a.session.mailbox.calendars.retain(|c| c.id != cal_id);
    a.session.mailbox.calendars.push(Calendar {
        id: cal_id,
        name: "Work".into(),
        origin: Origin { account: id, id: cal_href, ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    let folder_id = 902;
    a.session.mailbox.contact_folders.push(mailcraft_model::contact_sync::ContactFolder {
        id: folder_id,
        account: id,
        name: "Contacts".into(),
        remote: card_href,
        writable: true,
        ..Default::default()
    });
    a.execute("calendar.new", json!({"calendar": cal_id, "title": "Standup", "start": "2026-12-01T10:00"})).unwrap();
    a.execute("people.new", json!({"name": "Carol", "emails": ["carol@example.org"], "folder": folder_id})).unwrap();

    let identity = a.dav_identity(id);
    let sent = a.dav_passwords_of(id);
    a.settle_dav_outcome(id, 0, false, false, DavProblem::WrongPassword, 0.0, &[], &[card_origin.to_string()], &sent, &identity);

    let push_jobs: Arc<Mutex<Vec<DavPushJob>>> = Arc::default();
    let push_jobs_c = push_jobs.clone();
    let (push_tx, push_rx) = std::sync::mpsc::channel();
    let push_rx = Mutex::new(Some(push_rx));
    a.services.dav_push = Some(Box::new(move |job: DavPushJob| {
        push_jobs_c.lock().unwrap().push(job);
        push_rx.lock().unwrap().take().unwrap()
    }));
    a.dav_tick();
    let push_job = push_jobs.lock().unwrap().pop().expect("healthy calendar push started");
    assert_eq!(push_job.upload.ops.len(), 1);
    assert!(!push_job.upload.ops[0].contacts);

    // Filtered contact op must not leave in-flight state in the engine; sent calendar op stays tracked.
    assert!(a.session.dav_sent.keys().all(|(acc, tag, _)| *acc != id || *tag == 0));
    assert!(a.session.dav_create_uids.keys().all(|(acc, tag, _)| *acc != id || *tag == 0));
    assert!(a.session.dav_in_flight_creates.keys().all(|(acc, tag, _)| *acc != id || *tag == 0));
    assert!(a.session.dav_sent.contains_key(&(id, 0, push_job.upload.ops[0].id)));
    assert!(a.session.dav_create_uids.contains_key(&(id, 0, push_job.upload.ops[0].id)));
    assert!(a.session.dav_in_flight_creates.contains_key(&(id, 0, push_job.upload.ops[0].id)));

    let items = push_job
        .upload
        .ops
        .iter()
        .map(|op| DavUploadedItem { id: op.id, href: op.href.clone(), new_etag: "\"2\"".into(), ..Default::default() })
        .collect();
    push_tx
        .send(DavPushDone {
            uploaded: DavUploaded {
                account: id,
                email: push_job.upload.email,
                server: push_job.upload.server,
                generation: push_job.upload.generation,
                signed_in: vec![cal_origin.into()],
                items,
                ..Default::default()
            },
        })
        .unwrap();
    a.dav_tick();

    // When only the refused contact op remains, push is withheld and leaves no in-flight state.
    a.dav.next = 0.0;
    a.dav.push_last = false;
    a.dav_tick();
    assert!(a.session.dav_sent.is_empty());
    assert!(a.session.dav_create_uids.is_empty());
    assert!(a.session.dav_in_flight_creates.is_empty());
}

#[test]
fn successful_push_preserves_download_more_state() {
    let (mut a, id, cal_id) = app_with_push(true);
    let identity = a.dav_identity(id);
    let sent = a.dav_passwords_of(id);
    a.settle_dav_outcome(id, 0, false, true, DavProblem::Limits, 0.0, &[HOME.into()], &[], &sent, &identity);
    assert!(a.dav.arriving(id, false), "download Limits+brought sets more");

    a.execute("calendar.new", json!({"calendar": cal_id, "title": "Standup", "start": "2026-12-01T10:00"})).unwrap();
    let push_jobs: Arc<Mutex<Vec<DavPushJob>>> = Arc::default();
    let push_jobs_c = push_jobs.clone();
    let (push_tx, push_rx) = std::sync::mpsc::channel();
    let push_rx = Mutex::new(Some(push_rx));
    a.services.dav_push = Some(Box::new(move |job: DavPushJob| {
        push_jobs_c.lock().unwrap().push(job);
        push_rx.lock().unwrap().take().unwrap()
    }));
    a.dav.next = 0.0;
    a.dav.push_last = false;
    a.dav_tick();
    let push_job = push_jobs.lock().unwrap().pop().expect("push started");
    let items = push_job
        .upload
        .ops
        .iter()
        .map(|op| DavUploadedItem { id: op.id, href: op.href.clone(), new_etag: "\"2\"".into(), ..Default::default() })
        .collect();
    push_tx
        .send(DavPushDone {
            uploaded: DavUploaded {
                account: id,
                email: push_job.upload.email,
                server: push_job.upload.server,
                generation: push_job.upload.generation,
                signed_in: vec![HOME.into()],
                items,
                ..Default::default()
            },
        })
        .unwrap();
    a.dav_tick();

    assert!(a.dav.arriving(id, false), "successful upload must not clear download continuation state");
}

#[test]
fn refused_contact_origin_filters_only_refused_origin_and_protects_omitted_home_books() {
    let (mut a, id, cal_id) = app_with_push(true);
    let cal_origin = "https://cal.example.org";
    let card1_origin = "https://card1.example.org";
    let card2_origin = "https://card2.example.org";
    let cal_href = format!("{cal_origin}/cal/ada/work/");
    let card1_href = format!("{card1_origin}/card/ada/book1/");
    let card2_href = format!("{card2_origin}/card/ada/book2/");
    {
        let dav = a.session.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap();
        dav.calendar_homes = vec![format!("{cal_origin}/cal/ada/")];
        dav.contact_homes = vec![format!("{card1_origin}/card/ada/"), format!("{card2_origin}/card/ada/")];
        dav.collections = vec![
            DavCollectionState { href: cal_href.clone(), contacts: false, read_only: false, ..Default::default() },
            DavCollectionState { href: card1_href.clone(), contacts: true, read_only: false, ..Default::default() },
            DavCollectionState { href: card2_href.clone(), contacts: true, read_only: false, ..Default::default() },
        ];
    }
    a.session.mailbox.calendars.retain(|c| c.id != cal_id);
    a.session.mailbox.calendars.push(Calendar {
        id: cal_id,
        name: "Work".into(),
        origin: Origin { account: id, id: cal_href, ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    a.session.mailbox.contact_folders.push(mailcraft_model::contact_sync::ContactFolder {
        id: 903,
        account: id,
        name: "Book 1".into(),
        remote: card1_href.clone(),
        writable: true,
        ..Default::default()
    });
    a.session.mailbox.contact_folders.push(mailcraft_model::contact_sync::ContactFolder {
        id: 904,
        account: id,
        name: "Book 2".into(),
        remote: card2_href.clone(),
        writable: true,
        ..Default::default()
    });
    a.passwords.insert(id, "mail".into());
    a.dav_passwords.insert((id, card2_origin.into()), "good".into());
    a.execute("people.new", json!({"name": "Refused", "emails": ["r@example.org"], "folder": 903})).unwrap();
    a.execute("people.new", json!({"name": "Healthy", "emails": ["h@example.org"], "folder": 904})).unwrap();

    // Refuse only card1_origin.
    let identity = a.dav_identity(id);
    let sent = a.dav_passwords_of(id);
    a.settle_dav_outcome(id, 0, false, false, DavProblem::WrongPassword, 0.0, &[], &[card1_origin.to_string()], &sent, &identity);

    // 1. Push sends only card2_origin op and card2_origin credentials.
    let push_jobs: Arc<Mutex<Vec<DavPushJob>>> = Arc::default();
    let push_jobs_c = push_jobs.clone();
    let (push_tx, push_rx) = std::sync::mpsc::channel();
    let push_rx = Mutex::new(Some(push_rx));
    a.services.dav_push = Some(Box::new(move |job: DavPushJob| {
        push_jobs_c.lock().unwrap().push(job);
        push_rx.lock().unwrap().take().unwrap()
    }));
    a.dav_tick();
    let push_job = push_jobs.lock().unwrap().pop().expect("healthy card2 push started");
    assert_eq!(push_job.upload.ops.len(), 1);
    assert_eq!(push_job.upload.ops[0].collection_href, card2_href);
    assert!(!push_job.passwords.contains_key(card1_origin));
    assert!(push_job.passwords.contains_key(card2_origin));
    let items = push_job
        .upload
        .ops
        .iter()
        .map(|op| DavUploadedItem { id: op.id, href: op.href.clone(), new_etag: "\"2\"".into(), ..Default::default() })
        .collect();
    push_tx
        .send(DavPushDone {
            uploaded: DavUploaded {
                account: id,
                email: push_job.upload.email,
                server: push_job.upload.server,
                generation: push_job.upload.generation,
                signed_in: vec![card2_origin.into()],
                items,
                ..Default::default()
            },
        })
        .unwrap();
    a.dav_tick();

    // 2. Unified pull keeps card2_origin contact_home/collection and omits card1_origin;
    //    when its listing comes back, omitted card1_origin addressbook is not deleted.
    let pull_jobs: Arc<Mutex<Vec<DavJob>>> = Arc::default();
    let pull_jobs_c = pull_jobs.clone();
    let (pull_tx, pull_rx) = std::sync::mpsc::channel();
    let pull_rx = Mutex::new(Some(pull_rx));
    a.services.dav = Some(Box::new(move |job: DavJob| {
        pull_jobs_c.lock().unwrap().push(job);
        pull_rx.lock().unwrap().take().unwrap()
    }));
    a.dav.next = 0.0;
    a.dav.push_last = true;
    a.dav.contacts.last = true;
    a.dav_tick();
    let pull_job = pull_jobs.lock().unwrap().pop().expect("unified pull started");
    assert_eq!(pull_job.ask.contact_homes, vec![format!("{card2_origin}/card/ada/")]);
    assert!(pull_job.ask.collections.iter().all(|c| !c.contacts || c.href == card2_href));
    assert!(!pull_job.passwords.contains_key(card1_origin));
    assert!(pull_job.passwords.contains_key(card2_origin));

    pull_tx
        .send(DavDone {
            download: DavDownload {
                account: id,
                email: pull_job.ask.email,
                server: pull_job.ask.server,
                generation: pull_job.ask.generation,
                signed_in: vec![cal_origin.into(), card2_origin.into()],
                listing: Some(DavListing {
                    complete: true,
                    contact_homes_listed: true,
                    addressbooks: vec![DavCalendar { href: card2_href.clone(), name: "Book 2".into(), ..Default::default() }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        })
        .unwrap();
    a.dav_tick();

    assert!(a.session.mailbox.contact_folders.iter().any(|f| f.remote == card1_href), "addressbook on omitted contact_home must not be deleted");
    assert!(
        a.session.mailbox.account(id).unwrap().dav.as_ref().unwrap().collections.iter().any(|c| c.href == card1_href),
        "collection state on omitted contact_home must not be deleted"
    );
}
