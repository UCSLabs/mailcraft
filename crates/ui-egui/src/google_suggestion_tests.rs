// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! When the window suggests Google sign-in for a Google account on an app password (#984), and
//! when it doesn't. Synthetic accounts and registrations only; nothing signs in anywhere.

use std::sync::{Arc, Mutex, mpsc};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mailcraft_model::Id;
use serde_json::json;

use super::{due, offer};
use crate::dialogs::Dialog;
use crate::forms::Form;
use crate::{MailApp, Services, Session, SignInRequest};

const NOW: i64 = 1_780_000_000;

fn gmail(app: &mut MailApp, email: &str) -> Id {
    app.execute(
        "account.add",
        json!({
            "email": email, "auth": "password",
            "incoming": {"host":"imap.gmail.com","port":993,"security":"tls"},
            "outgoing": {"host":"smtp.gmail.com","port":465,"security":"tls"}
        }),
    )
    .unwrap()["id"]
        .as_u64()
        .unwrap()
}

/// The sample mailbox, a build that can sign in with Google (a stand-in host that records the
/// sign-ins asked for and never answers), and one Gmail account on an app password.
fn setup() -> (MailApp, Id, Arc<Mutex<Vec<String>>>) {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    app.services.google_client_id = "synthetic-native.apps.googleusercontent.com".into();
    app.services.google_client_secret = "synthetic-public-client-registration".into();
    let asked: Arc<Mutex<Vec<String>>> = Default::default();
    let log = asked.clone();
    let waiting: Arc<Mutex<Vec<mpsc::Sender<_>>>> = Default::default();
    app.services.sign_in = Some(Box::new(move |req: SignInRequest| {
        log.lock().unwrap().push(req.email.clone());
        let (tx, rx) = mpsc::channel();
        waiting.lock().unwrap().push(tx);
        rx
    }));
    let id = gmail(&mut app, "owner@gmail.com");
    (app, id, asked)
}

#[test]
fn a_gmail_account_on_an_app_password_is_offered_google_sign_in_once_a_run() {
    let (mut app, id, _) = setup();
    assert_eq!(due(&app), Some(id));
    offer(&mut app);
    assert_eq!(app.google_suggestion.on_screen, Some(id));
    // Not now: closed, and not put again in this run.
    assert_eq!(app.run("ui.dismissGoogleSignInSuggestion", json!({})).unwrap()["dismissed"], true);
    assert_eq!(app.google_suggestion.on_screen, None);
    assert_eq!(due(&app), None);
    assert!(app.prefs().google_suggestion_off.is_empty());
    // The next run asks again.
    let prefs = app.prefs();
    app.google_suggestion = Default::default();
    app.apply_prefs(prefs);
    assert_eq!(due(&app), Some(id));
}

#[test]
fn dont_show_again_is_kept_for_that_address_alone() {
    let (mut app, id, _) = setup();
    offer(&mut app);
    app.run("ui.dismissGoogleSignInSuggestion", json!({"forGood": true})).unwrap();
    assert_eq!(app.prefs().google_suggestion_off, ["owner@gmail.com"]);
    let prefs = app.prefs();
    app.google_suggestion = Default::default();
    app.apply_prefs(prefs);
    assert_eq!(due(&app), None);
    // An app-password account added later is still asked once.
    let other = gmail(&mut app, "Second@Gmail.com");
    assert_eq!(due(&app), Some(other));
    assert_ne!(other, id);
}

#[test]
fn nothing_is_offered_where_google_sign_in_cant_be_used() {
    // No registration in this build.
    let (mut app, _, _) = setup();
    app.services.google_client_id.clear();
    assert_eq!(due(&app), None);
    // No host to sign in with (the browser build, the CLI's headless window).
    let (mut app, _, _) = setup();
    app.services.sign_in = None;
    assert_eq!(due(&app), None);
    // An account that already signs in with Google, or isn't Google's.
    let (mut app, id, _) = setup();
    app.execute("account.edit", json!({"id": id, "auth": "oauth2", "provider": "google", "clientId": "synthetic-native.apps.googleusercontent.com"}))
        .unwrap();
    assert_eq!(due(&app), None);
    let (mut app, id, _) = setup();
    app.execute("account.edit", json!({"id": id, "incoming": {"host":"imap.example.org","port":993,"security":"tls"}})).unwrap();
    assert_eq!(due(&app), None);
}

#[test]
fn never_over_a_dialog_and_never_put_by_a_command() {
    let (mut app, id, _) = setup();
    app.run("ui.dialog", json!({"name": "about"})).unwrap();
    assert_eq!(due(&app), None);
    app.dialog = None;
    // Commands, as the CLI, MCP and the control channel run them, never put it up.
    app.run("view.mail", json!({})).unwrap();
    assert_eq!(app.run("ui.dismissGoogleSignInSuggestion", json!({"forGood": true})).unwrap()["dismissed"], false);
    assert_eq!(app.google_suggestion.on_screen, None);
    assert!(app.prefs().google_suggestion_off.is_empty());
    assert_eq!(due(&app), Some(id));
}

fn window(app: MailApp) -> Harness<'static, MailApp> {
    let mut h = Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut MailApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    h.run_steps(6);
    h
}

fn says(h: &Harness<'static, MailApp>, text: &str) -> bool {
    h.query_all_by_label_contains(text).next().is_some()
}

#[test]
fn the_window_holds_nothing_back_and_not_now_closes_it() {
    let (app, id, asked) = setup();
    let mut h = window(app);
    assert_eq!(h.state().google_suggestion.on_screen, Some(id));
    assert!(says(&h, "owner@gmail.com signs in with an app password"));
    assert!(h.state().dialog.is_none(), "no dialog, no shade: the window behind keeps working");
    // The window behind still takes commands while it is up.
    h.state_mut().run("view.calendar", json!({})).unwrap();
    h.run_steps(3);
    assert!(says(&h, "Switch to Google sign-in?"));
    h.get_by_role_and_label(Role::Button, "Not now").click();
    h.run_steps(4);
    assert_eq!(h.state().google_suggestion.on_screen, None);
    assert!(!says(&h, "Switch to Google sign-in?"));
    assert!(asked.lock().unwrap().is_empty(), "nothing is sent");
}

#[test]
fn switch_opens_the_accounts_settings_with_google_sign_in_started() {
    let (app, id, asked) = setup();
    let mut h = window(app);
    h.get_by_role_and_label(Role::CheckBox, "Don't show this again for this account").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Switch to Google sign-in").click();
    h.run_steps(5);
    assert!(matches!(&h.state().dialog, Some(Dialog::Form(Form::Account(_)))));
    assert_eq!(asked.lock().unwrap().as_slice(), ["owner@gmail.com"]);
    assert_eq!(h.state().prefs().google_suggestion_off, ["owner@gmail.com"]);
    assert!(h.state().session.mailbox.account(id).is_some_and(|a| a.oauth.is_none()), "nothing changes until Google answers");
}
