// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Google Calendar in the window (#2602): asked for with the mail at setup and on when the owner
//! left it ticked, "Turn On" asking Google for the calendar alone, File › Info showing it as off
//! when the sign-in doesn't allow it (and a typed server's line as it was), and a renewed sign-in
//! held only for the settings the account still has.

use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};

use mailcraft_engine::Session;
use mailcraft_model::dav_google::GOOGLE_CALENDAR_SCOPE;
use mailcraft_model::secret::Secret;
use mailcraft_model::sync::Tokens;
use mailcraft_model::{DavDownload, Id, OAuth, OAuthProvider};
use serde_json::json;

use crate::{DavDone, DavJob, MailApp, Services, SignInRequest};

const NOW: i64 = 1_791_993_600;
const MAIL: &str = "https://mail.google.com/ openid email";

fn app() -> (MailApp, Id) {
    let session = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0);
    let mut a = MailApp::new(session, Services::default());
    a.autosave = false;
    a.session.dav_enabled = true;
    let id = a
        .execute("account.add", json!({"email": "ada@example.org", "incoming": {"host": "imap.gmail.com"}, "outgoing": {"host": "smtp.gmail.com"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    a.session.mailbox.account_mut(id).unwrap().oauth = Some(OAuth { provider: OAuthProvider::Google, ..Default::default() });
    (a, id)
}

fn tokens(granted: &str) -> Tokens {
    Tokens {
        access: Secret::new("test-only-access"),
        refresh: Secret::new("test-only-refresh"),
        expires_at: mailcraft_time::now() + 3600,
        email: "ada@example.org".into(),
        granted_scope: granted.into(),
        ..Default::default()
    }
}

/// Sign-ins asked for, which never come back.
fn signing_ins(a: &mut MailApp) -> Arc<Mutex<Vec<SignInRequest>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let kept = asked.clone();
    a.services.sign_in = Some(Box::new(move |request: SignInRequest| -> Receiver<Result<Tokens, String>> {
        kept.lock().unwrap().push(request);
        channel().1
    }));
    asked
}

#[test]
fn a_setup_sign_in_that_kept_the_calendar_ticked_turns_google_calendar_on() {
    let (mut a, id) = app();
    a.adopt_tokens(id, tokens(&format!("{MAIL} {GOOGLE_CALENDAR_SCOPE}")));
    assert!(a.session.mailbox.account(id).unwrap().google_calendar());
}

#[test]
fn a_setup_sign_in_without_the_calendar_leaves_the_mail_alone_and_the_calendar_off() {
    let (mut a, id) = app();
    a.adopt_tokens(id, tokens(MAIL));
    assert!(!a.session.mailbox.account(id).unwrap().google_calendar());
    assert!(a.tokens.contains_key(&id), "the mail goes on with the sign-in it has");
}

#[test]
fn turn_on_asks_google_for_the_calendar_alone_when_the_sign_in_doesnt_allow_it() {
    let (mut a, id) = app();
    a.tokens.insert(id, tokens(MAIL));
    let asked = signing_ins(&mut a);
    crate::dav_settings::turn_google_calendar(&mut a, id, true, false, false);
    assert!(a.session.mailbox.account(id).unwrap().google_calendar());
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].calendar_only, "only what is missing, not a whole sign-in again");
    assert!(!asked[0].graph && !asked[0].mail_only);
}

#[test]
fn turn_on_with_a_sign_in_that_allows_the_calendar_asks_nothing() {
    let (mut a, id) = app();
    a.tokens.insert(id, tokens(&format!("{MAIL} {GOOGLE_CALENDAR_SCOPE}")));
    let asked = signing_ins(&mut a);
    crate::dav_settings::turn_google_calendar(&mut a, id, true, false, true);
    assert!(a.session.mailbox.account(id).unwrap().google_calendar());
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn a_mail_sign_in_never_asks_for_the_calendar_alone() {
    let (mut a, id) = app();
    let asked = signing_ins(&mut a);
    a.services.sync = Some(Box::new(|_| channel().1));
    a.execute("account.googleCalendar", json!({"id": id, "on": true})).unwrap();
    a.start_sync(&json!({"account": id})).unwrap();
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 1, "Send/Receive asked for a sign-in");
    assert!(!asked[0].calendar_only);
}

fn shown(mut draw: impl FnMut(&mut egui::Ui)) -> Vec<String> {
    let ctx = egui::Context::default();
    crate::theme::install_fonts(&ctx);
    ctx.run_ui(egui::RawInput::default(), &mut draw).textures_delta.clear();
    let mut out = ctx.run_ui(egui::RawInput::default(), draw);
    out.textures_delta.clear();
    fn text(shape: &egui::Shape, into: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => into.push(t.galley.text().to_string()),
            egui::Shape::Vec(all) => all.iter().for_each(|s| text(s, into)),
            _ => {}
        }
    }
    let mut all = Vec::new();
    out.shapes.iter().for_each(|c| text(&c.shape, &mut all));
    all
}

fn info(a: &mut MailApp, id: Id) -> Vec<String> {
    let account = a.session.mailbox.account(id).unwrap().clone();
    let t = crate::theme::Tokens::light();
    shown(|ui| {
        crate::dav_settings::info_row(a, ui, &t, &account);
    })
}

#[test]
fn info_shows_the_calendar_as_off_when_the_sign_in_left_it_out() {
    let (mut a, id) = app();
    a.execute("account.googleCalendar", json!({"id": id, "on": true})).unwrap();
    a.tokens.insert(id, tokens(&format!("{MAIL} {GOOGLE_CALENDAR_SCOPE}")));
    assert!(info(&mut a, id).iter().any(|t| t == "Google Calendar: on"));
    a.tokens.insert(id, tokens(MAIL));
    assert!(info(&mut a, id).iter().any(|t| t == "Google Calendar: off (not allowed when you signed in)"));
}

#[test]
fn a_google_account_with_a_typed_server_keeps_that_servers_line() {
    let (mut a, id) = app();
    a.execute("account.davSet", json!({"id": id, "calendarHomes": ["https://dav.example.net/cal/ada/"]})).unwrap();
    let texts = info(&mut a, id);
    assert!(texts.iter().any(|t| t == "Change…"), "{texts:?}");
    assert!(!texts.iter().any(|t| t.starts_with("Google Calendar")), "{texts:?}");
}

#[test]
fn a_renewal_brought_back_under_settings_changed_since_is_not_held() {
    let (mut a, id) = app();
    a.execute("account.googleCalendar", json!({"id": id, "on": true})).unwrap();
    a.tokens.insert(id, tokens(&format!("{MAIL} {GOOGLE_CALENDAR_SCOPE}")));
    let renewed = Tokens { access: Secret::new("test-only-renewed"), ..tokens(&format!("{MAIL} {GOOGLE_CALENDAR_SCOPE}")) };
    let started = Arc::new(Mutex::new(0));
    let count = started.clone();
    a.services.dav = Some(Box::new(move |job: DavJob| {
        *count.lock().unwrap() += 1;
        let (send, receive) = channel();
        let download = DavDownload { account: job.ask.account, email: job.ask.email.clone(), server: job.ask.server.clone(), ..Default::default() };
        // (A refresh answer may name nobody: it passes for anyone's.)
        send.send(DavDone { download, renewed: Some(Tokens { email: String::new(), ..renewed.clone() }) }).unwrap();
        receive
    }));
    a.dav_tick();
    assert_eq!(*started.lock().unwrap(), 1, "the job went out");
    // While it was out, the account was given another address: its sign-in went with the old one.
    a.session.mailbox.account_mut(id).unwrap().email = "ada@example.net".into();
    a.tokens.remove(&id);
    a.dav_tick();
    assert!(!a.tokens.contains_key(&id), "the old address's renewal isn't the account's now");
}

#[test]
fn a_calendar_set_up_but_not_allowed_can_still_be_turned_off_from_info() {
    let (mut a, id) = app();
    a.execute("account.googleCalendar", json!({"id": id, "on": true})).unwrap();
    a.tokens.insert(id, tokens(MAIL));
    let texts = info(&mut a, id);
    assert!(texts.iter().any(|t| t == "Turn On") && texts.iter().any(|t| t == "Turn Off"), "{texts:?}");
    crate::dav_settings::turn_google_calendar(&mut a, id, false, true, false);
    assert!(!a.session.mailbox.account(id).unwrap().google_calendar());
}

#[test]
fn a_google_account_without_a_server_keeps_its_way_to_set_one_up() {
    let (mut a, id) = app();
    let texts = info(&mut a, id);
    assert!(texts.iter().any(|t| t == "Google Calendar: off"), "{texts:?}");
    assert!(texts.iter().any(|t| t == "Set Up…"), "{texts:?}");
}

/// A Google Calendar job that renews the sign-in, and how many went out.
fn renewing(a: &mut MailApp) -> Arc<Mutex<u32>> {
    let renewed = Tokens { access: Secret::new("test-only-renewed"), ..tokens(&format!("{MAIL} {GOOGLE_CALENDAR_SCOPE}")) };
    let started = Arc::new(Mutex::new(0));
    let count = started.clone();
    a.services.dav = Some(Box::new(move |job: DavJob| {
        *count.lock().unwrap() += 1;
        let (send, receive) = channel();
        let download = DavDownload {
            account: job.ask.account,
            email: job.ask.email.clone(),
            server: job.ask.server.clone(),
            generation: job.ask.generation,
            ..Default::default()
        };
        send.send(DavDone { download, renewed: Some(renewed.clone()) }).unwrap();
        receive
    }));
    started
}

#[test]
fn a_renewal_is_held_only_under_the_client_the_job_started_with() {
    // As it was: the renewal is the account's.
    let (mut a, id) = app();
    a.execute("account.googleCalendar", json!({"id": id, "on": true})).unwrap();
    a.tokens.insert(id, tokens(&format!("{MAIL} {GOOGLE_CALENDAR_SCOPE}")));
    let started = renewing(&mut a);
    a.dav_tick();
    a.dav_tick();
    assert_eq!(*started.lock().unwrap(), 1);
    assert_eq!(a.tokens.get(&id).map(|t| t.access.as_str().to_string()).as_deref(), Some("test-only-renewed"));

    // Another Google client chosen while it was out: its sign-in went, and the renewal goes too.
    let (mut a, id) = app();
    a.execute("account.googleCalendar", json!({"id": id, "on": true})).unwrap();
    a.tokens.insert(id, tokens(&format!("{MAIL} {GOOGLE_CALENDAR_SCOPE}")));
    let started = renewing(&mut a);
    a.dav_tick();
    assert_eq!(*started.lock().unwrap(), 1);
    a.ui.google_client_id = "another-test-client".into();
    a.tokens.remove(&id);
    a.dav_tick();
    assert!(!a.tokens.contains_key(&id), "a renewal under the old client isn't held");
}

#[test]
fn a_google_job_that_couldnt_start_is_counted_as_trouble() {
    let (mut a, id) = app();
    a.execute("account.googleCalendar", json!({"id": id, "on": true})).unwrap();
    a.tokens.insert(id, tokens(&format!("{MAIL} {GOOGLE_CALENDAR_SCOPE}")));
    // (Settings changed before, as when it was turned off and on again.)
    a.session.dav_generation.insert(id, 3);
    // (Its thread is gone before it answers.)
    a.services.dav = Some(Box::new(|_: DavJob| channel().1));
    a.dav_tick();
    a.dav_tick();
    assert_eq!(a.dav_trouble(id), Some(mailcraft_model::DavProblem::Unreachable));
}
