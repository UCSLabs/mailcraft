// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! When the window suggests Google sign-in for a Google account on an app password (#984), and
//! when it doesn't. Synthetic accounts and registrations only; nothing signs in anywhere.

use std::sync::{Arc, Mutex, mpsc};

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mailcraft_model::sync::Tokens;
use mailcraft_model::{GoaAccount, Id};
use serde_json::json;

use super::{due, offer, sane};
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

type Answers = Arc<Mutex<Vec<mpsc::Sender<Result<Tokens, String>>>>>;

/// The sample mailbox, a build that can sign in with Google (a stand-in host that records the
/// sign-ins asked for and answers only when told), and one Gmail account on an app password.
fn setup() -> (MailApp, Id, Arc<Mutex<Vec<String>>>) {
    let (app, id, asked, _) = setup_answered();
    (app, id, asked)
}

fn setup_answered() -> (MailApp, Id, Arc<Mutex<Vec<String>>>, Answers) {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    app.services.google_client_id = "synthetic-native.apps.googleusercontent.com".into();
    app.services.google_client_secret = "synthetic-public-client-registration".into();
    let asked: Arc<Mutex<Vec<String>>> = Default::default();
    let log = asked.clone();
    let waiting: Answers = Default::default();
    let answers = waiting.clone();
    app.services.sign_in = Some(Box::new(move |req: SignInRequest| {
        log.lock().unwrap().push(req.email.clone());
        let (tx, rx) = mpsc::channel();
        waiting.lock().unwrap().push(tx);
        rx
    }));
    let id = gmail(&mut app, "owner@example.org");
    (app, id, asked, answers)
}

fn dismiss(app: &mut MailApp, id: Id, for_good: bool) -> serde_json::Value {
    app.run("ui.dismissGoogleSignInSuggestion", json!({"account": id, "forGood": for_good})).unwrap()
}

#[test]
fn a_gmail_account_on_an_app_password_is_offered_google_sign_in_once_a_run() {
    let (mut app, id, _) = setup();
    assert_eq!(due(&app), Some(id));
    offer(&mut app);
    assert_eq!(app.google_suggestion.on_screen, Some(id));
    // Not now: closed, and not put again in this run.
    assert_eq!(dismiss(&mut app, id, false)["dismissed"], true);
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
    dismiss(&mut app, id, true);
    assert_eq!(app.prefs().google_suggestion_off, ["owner@example.org"]);
    let prefs = app.prefs();
    app.google_suggestion = Default::default();
    app.apply_prefs(prefs);
    assert_eq!(due(&app), None);
    // An app-password account added later is still asked once.
    let other = gmail(&mut app, "Second@Example.org");
    assert_eq!(due(&app), Some(other));
    assert_ne!(other, id);
    // Kept as the address is compared: lower case.
    offer(&mut app);
    dismiss(&mut app, other, true);
    assert_eq!(app.prefs().google_suggestion_off, ["owner@example.org", "second@example.org"]);
}

#[test]
fn an_answer_for_one_account_never_closes_anothers() {
    // Two eligible accounts: one at a time, the second only once the first is answered.
    let (mut app, id, _) = setup();
    let other = gmail(&mut app, "second@example.org");
    offer(&mut app);
    assert_eq!(app.google_suggestion.on_screen, Some(id));
    assert_eq!(due(&app), None);
    dismiss(&mut app, id, false);
    offer(&mut app);
    assert_eq!(app.google_suggestion.on_screen, Some(other));
    // An answer given for the first (an agent's, approved late) leaves the second's window.
    assert_eq!(dismiss(&mut app, id, true)["dismissed"], false);
    assert_eq!(app.google_suggestion.on_screen, Some(other));
    assert!(app.prefs().google_suggestion_off.is_empty());
    assert!(app.run("ui.dismissGoogleSignInSuggestion", json!({"forGood": true})).is_err(), "the account is required");
    assert_eq!(app.google_suggestion.on_screen, Some(other));
}

#[test]
fn a_new_mailbox_starts_the_suggestion_afresh() {
    let (mut app, id, _) = setup();
    offer(&mut app);
    assert_eq!(app.google_suggestion.on_screen, Some(id));
    app.execute("file.new", json!({})).unwrap();
    app.drop_secrets_if_replaced();
    assert_eq!(app.google_suggestion.on_screen, None, "its account id is the old mailbox's");
    assert!(app.google_suggestion.put.is_empty());
    // An account here at an id the old mailbox's suggestion was put for is still asked.
    let again = gmail(&mut app, "another@example.org");
    assert_eq!(due(&app), Some(again));
}

#[test]
fn the_kept_list_is_cleaned_as_it_is_read() {
    let mut list = vec![" Old@Example.org ".to_string(), "x".repeat(255), "y".repeat(2000), "new@example.org".into(), "old@example.org".into()];
    sane(&mut list);
    assert_eq!(list, ["new@example.org", "old@example.org"]);
    let mut many: Vec<String> = (0..250).map(|n| format!("a{n}@example.org")).collect();
    sane(&mut many);
    assert_eq!(many.len(), super::MAX_KEPT);
    assert_eq!(many.first().map(String::as_str), Some("a50@example.org"), "the newest are kept");
    assert_eq!(many.last().map(String::as_str), Some("a249@example.org"));
}

#[test]
fn nothing_is_offered_where_google_sign_in_cant_be_used() {
    // No registration in this build.
    let (mut app, _, _) = setup();
    app.services.google_client_id.clear();
    assert_eq!(due(&app), None);
    let (mut app, _, _) = setup();
    app.services.google_client_secret.clear();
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
    // One from GNOME Online Accounts, or a shared mailbox.
    for change in [0, 1] {
        let (mut app, id, _) = setup();
        let other = app.session.mailbox.accounts.iter().map(|a| a.id).find(|a| *a != id).unwrap();
        let a = app.session.mailbox.accounts.iter_mut().find(|a| a.id == id).unwrap();
        if change == 0 {
            a.goa = Some(GoaAccount { id: "synthetic".into(), provider: "google".into() });
        } else {
            a.shared_of = Some(other);
        }
        assert_eq!(due(&app), None);
    }
}

/// A sign-in under way for `account`, which waits for an answer while `_tx` is kept.
fn signing_in(app: &MailApp, account: Id) -> (crate::SigningIn, mpsc::Sender<Result<Tokens, String>>) {
    let (tx, rx) = mpsc::channel();
    let s = crate::SigningIn {
        graph: false,
        favorites: false,
        quiet: true,
        account,
        snapshot: None,
        shared: None,
        sync: false,
        browser: false,
        opening: app.session.openings(),
        client: String::new(),
        rx,
        cancel: Default::default(),
    };
    (s, tx)
}

#[test]
fn never_while_the_mailbox_is_held_back() {
    let (mut app, id, _) = setup();
    app.data_removed = true;
    assert_eq!(due(&app), None);
    app.data_removed = false;
    app.unconfirmed = true;
    assert_eq!(due(&app), None);
    app.unconfirmed = false;
    let (s, _tx) = signing_in(&app, id);
    app.signing_in = Some(s);
    assert_eq!(due(&app), None);
    app.signing_in = None;
    // A mailbox still being read. (Only the waiting window has one, and its frame draws the
    // opening screen alone, so the window is never drawn then: this is the guard on its own.)
    let (_arrive, rx) = mpsc::channel();
    app.opening = Some(crate::opening::Opening::new(
        rx,
        Default::default(),
        Box::new(|_| MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default())),
    ));
    assert_eq!(due(&app), None);
    app.opening = None;
    assert_eq!(due(&app), Some(id));
}

#[test]
fn never_over_a_dialog_and_never_put_by_a_command() {
    let (mut app, id, _) = setup();
    app.run("ui.dialog", json!({"name": "about"})).unwrap();
    assert_eq!(due(&app), None);
    app.dialog = None;
    // Commands, as the CLI, MCP and the control channel run them, never put it up.
    app.run("view.mail", json!({})).unwrap();
    assert_eq!(dismiss(&mut app, id, true)["dismissed"], false);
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
    assert!(says(&h, "owner@example.org signs in with an app password"));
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
fn the_window_is_hidden_and_kept_while_it_is_held_back() {
    let (app, id, _) = setup();
    let mut h = window(app);
    assert!(says(&h, "Switch to Google sign-in?"));
    let client = h.state().services.google_client_id.clone();
    for hold in 0..5 {
        let mut _waiting = None;
        let app = h.state_mut();
        match hold {
            0 => app.unconfirmed = true,
            1 => app.data_removed = true,
            2 => app.run("ui.dialog", json!({"name": "about"})).map(|_| ()).unwrap(),
            3 => {
                let (s, tx) = signing_in(app, id);
                app.signing_in = Some(s);
                _waiting = Some(tx);
            }
            _ => app.services.google_client_id.clear(),
        }
        h.run_steps(3);
        assert!(!says(&h, "Switch to Google sign-in?"), "held back ({hold}): not shown");
        assert_eq!(h.state().google_suggestion.on_screen, Some(id), "but kept ({hold})");
        let app = h.state_mut();
        app.unconfirmed = false;
        app.data_removed = false;
        app.dialog = None;
        app.signing_in = None;
        app.services.google_client_id = client.clone();
        h.run_steps(3);
        assert!(says(&h, "Switch to Google sign-in?"), "shown again ({hold})");
    }
}

#[test]
fn the_close_button_and_escape_close_it() {
    // The ×: as Not now, and Don't show this again is kept only when ticked.
    for ticked in [false, true] {
        let (app, id, _) = setup();
        let mut h = window(app);
        if ticked {
            h.get_by_role_and_label(Role::CheckBox, "Don't show this again for this account").click();
            h.run_steps(2);
        }
        h.get_by_label("Close window").click();
        h.run_steps(3);
        assert_eq!(h.state().google_suggestion.on_screen, None);
        assert!(!says(&h, "Switch to Google sign-in?"));
        let kept: &[&str] = if ticked { &["owner@example.org"] } else { &[] };
        assert_eq!(h.state().prefs().google_suggestion_off, kept);
        assert_eq!(due(h.state()), None, "not again until the mailbox is next opened ({id})");
    }
    // Escape: Not now, and nothing is kept, ticked or not.
    let (app, _, _) = setup();
    let mut h = window(app);
    h.get_by_role_and_label(Role::CheckBox, "Don't show this again for this account").click();
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().google_suggestion.on_screen, None);
    assert!(!says(&h, "Switch to Google sign-in?"));
    assert!(h.state().prefs().google_suggestion_off.is_empty());
}

#[test]
fn dont_show_again_with_not_now_is_kept() {
    let (app, _, _) = setup();
    let mut h = window(app);
    h.get_by_role_and_label(Role::CheckBox, "Don't show this again for this account").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Not now").click();
    h.run_steps(3);
    assert_eq!(h.state().prefs().google_suggestion_off, ["owner@example.org"]);
}

fn signed_in(email: &str) -> Tokens {
    Tokens {
        email: email.into(),
        access: "synthetic-access-token".into(),
        refresh: "synthetic-refresh-token".into(),
        expires_at: mailcraft_time::now() + 3600,
        name: "Synthetic Owner".into(),
        ..Default::default()
    }
}

/// Switch with Don't show this again ticked: kept only once Google sign-in has taken the app
/// password's place; a sign-in called off or refused, or the settings closed while it waits,
/// leaves it able to come back.
#[test]
fn switch_opens_the_accounts_settings_and_dont_show_again_waits_for_it_to_succeed() {
    for (works, closed) in [(true, false), (false, false), (false, true)] {
        let (app, id, asked, answers) = setup_answered();
        let mut h = window(app);
        h.get_by_role_and_label(Role::CheckBox, "Don't show this again for this account").click();
        h.run_steps(2);
        h.get_by_role_and_label(Role::Button, "Switch to Google sign-in").click();
        h.run_steps(5);
        assert!(matches!(&h.state().dialog, Some(Dialog::Form(Form::Account(_)))));
        assert_eq!(asked.lock().unwrap().as_slice(), ["owner@example.org"]);
        assert!(h.state().prefs().google_suggestion_off.is_empty(), "not before the switch has worked");
        assert!(h.state().session.mailbox.account(id).is_some_and(|a| a.oauth.is_none()), "nothing changes until Google answers");
        assert_eq!(h.state().google_suggestion.switching, Some(id));
        if closed {
            h.state_mut().dialog = None;
            h.run_steps(3);
            assert_eq!(h.state().google_suggestion.switching, None, "the settings closed before it worked");
            continue;
        }
        let answer = if works { Ok(signed_in("owner@example.org")) } else { Err("The sign-in was cancelled".to_string()) };
        answers.lock().unwrap()[0].send(answer).unwrap();
        h.run_steps(6);
        if works {
            assert!(h.state().session.mailbox.account(id).is_some_and(|a| a.oauth.is_some()));
            assert_eq!(h.state().prefs().google_suggestion_off, ["owner@example.org"]);
        } else {
            assert!(h.state().session.mailbox.account(id).is_some_and(|a| a.oauth.is_none()));
            assert!(h.state().prefs().google_suggestion_off.is_empty(), "a failed switch lets it come back");
            assert_eq!(h.state().google_suggestion.switching, None, "nor is the tick kept for a later switch");
        }
    }
}

/// Cancelled on Google's sign-in page, or put back to an app password there, the switch Switch
/// started has ended: a tick given with it is not kept when the owner later switches from the
/// settings by hand (CodeRabbit on #3004).
#[test]
fn a_switch_called_off_in_the_settings_forgets_the_tick() {
    for action in [crate::account_setup::Action::Back, crate::account_setup::Action::GooglePassword] {
        let (app, id, asked, answers) = setup_answered();
        let mut h = window(app);
        h.get_by_role_and_label(Role::CheckBox, "Don't show this again for this account").click();
        h.run_steps(2);
        h.get_by_role_and_label(Role::Button, "Switch to Google sign-in").click();
        h.run_steps(5);
        assert_eq!(h.state().google_suggestion.switching, Some(id));
        h.state_mut().with_account_dialog(|setup, app| setup.act(app, action)).unwrap();
        h.run_steps(3);
        assert!(matches!(&h.state().dialog, Some(Dialog::Form(Form::Account(_)))), "{action:?}: the settings stay open");
        assert_eq!(h.state().google_suggestion.switching, None, "{action:?}: the switch was called off");
        // The owner switches by hand later, from the same settings: the tick isn't theirs.
        h.state_mut().with_account_dialog(|setup, app| setup.act(app, crate::account_setup::Action::ConvertToGoogle)).unwrap();
        h.run_steps(3);
        assert_eq!(asked.lock().unwrap().len(), 2, "{action:?}");
        answers.lock().unwrap()[1].send(Ok(signed_in("owner@example.org"))).unwrap();
        h.run_steps(6);
        assert!(h.state().session.mailbox.account(id).is_some_and(|a| a.oauth.is_some()), "{action:?}");
        assert!(h.state().prefs().google_suggestion_off.is_empty(), "{action:?}: kept only for the switch it was given with");
    }
}

/// `command` sent by an agent allowed nothing in advance: its answer when it has one now.
fn agent(app: &mut MailApp, params: serde_json::Value) -> (Option<serde_json::Value>, mpsc::Receiver<serde_json::Value>) {
    use crate::control::{ControlRequest, Outcome};
    let (req, rx) = ControlRequest::new("engine.execute", json!({"command": "ui.dismissGoogleSignInSuggestion", "params": params}));
    let out = crate::control::handle(app, &egui::Context::default(), &req.from_agent(Vec::new()));
    (if let Outcome::Done(v) = out { Some(v) } else { None }, rx)
}

/// An agent's dismissal is asked about only for the suggestion on screen, and the owner's yes
/// reaches that suggestion alone: never one put up later, for this account or another
/// (CodeRabbit on #3004).
#[test]
fn an_agents_dismissal_reaches_only_the_suggestion_on_screen_when_asked() {
    let (mut app, id, _) = setup();
    let other = gmail(&mut app, "second@example.org");
    offer(&mut app);
    assert_eq!(app.google_suggestion.on_screen, Some(id));
    // Another account's than the one on screen: nothing to ask the owner about.
    let (now, _rx) = agent(&mut app, json!({"account": other, "forGood": true}));
    assert!(app.asking.is_empty(), "not asked about a suggestion that isn't on screen");
    assert_eq!(now.unwrap()["result"]["dismissed"], false);
    // Asked about the one on screen; it is answered, and put up again before the owner's yes.
    let (now, rx) = agent(&mut app, json!({"account": id, "forGood": true}));
    assert!(now.is_none() && app.asking.len() == 1);
    dismiss(&mut app, id, false);
    app.google_suggestion.put.clear();
    offer(&mut app);
    assert_eq!(app.google_suggestion.on_screen, Some(id));
    crate::agent_gate::answer(&mut app, true);
    let r = rx.try_recv().unwrap();
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(app.google_suggestion.on_screen, Some(id), "the suggestion put up later stays");
    assert!(app.prefs().google_suggestion_off.is_empty());
    // The control: asked and answered about the same one, it is dismissed.
    let (_, rx) = agent(&mut app, json!({"account": id, "forGood": true}));
    crate::agent_gate::answer(&mut app, true);
    assert_eq!(rx.try_recv().unwrap()["result"]["dismissed"], true);
    assert_eq!(app.prefs().google_suggestion_off, ["owner@example.org"]);
}

/// [`agent`] for an agent the owner allowed `allow` in advance.
fn agent_allowed(
    app: &mut MailApp,
    params: serde_json::Value,
    allow: Vec<mailcraft_engine::agent::Class>,
) -> (Option<serde_json::Value>, mpsc::Receiver<serde_json::Value>) {
    use crate::control::{ControlRequest, Outcome};
    let (req, rx) = ControlRequest::new("engine.execute", json!({"command": "ui.dismissGoogleSignInSuggestion", "params": params}));
    let out = crate::control::handle(app, &egui::Context::default(), &req.from_agent(allow));
    (if let Outcome::Done(v) = out { Some(v) } else { None }, rx)
}

/// Held back behind a dialog, the suggestion isn't visible: an agent's dismissal of it is refused
/// unasked, and one asked about while it was visible does nothing once it is hidden. It is kept,
/// and comes back when the dialog closes (CodeRabbit on #3004).
#[test]
fn an_agents_dismissal_of_a_suggestion_held_back_is_refused_and_it_comes_back() {
    let (mut app, id, _) = setup();
    offer(&mut app);
    app.run("ui.dialog", json!({"name": "account", "id": id})).unwrap();
    assert!(app.dialog.is_some());
    // Asked while hidden: refused, nobody asked.
    let (now, _rx) = agent(&mut app, json!({"account": id, "forGood": true}));
    assert!(app.asking.is_empty(), "not asked about a suggestion the owner can't see");
    assert_eq!(now.unwrap()["result"]["dismissed"], false);
    // The command itself, run while hidden, does nothing either.
    assert_eq!(dismiss(&mut app, id, true)["dismissed"], false);
    assert_eq!(app.google_suggestion.on_screen, Some(id), "kept for when the dialog closes");
    assert!(app.prefs().google_suggestion_off.is_empty());
    // Asked while visible, hidden before the owner's yes: nothing is done.
    app.dialog = None;
    let (now, rx) = agent(&mut app, json!({"account": id, "forGood": true}));
    assert!(now.is_none() && app.asking.len() == 1);
    app.run("ui.dialog", json!({"name": "account", "id": id})).unwrap();
    crate::agent_gate::answer(&mut app, true);
    assert_eq!(rx.try_recv().unwrap()["ok"], false);
    app.dialog = None;
    assert_eq!(app.google_suggestion.on_screen, Some(id), "it comes back");
    assert!(app.prefs().google_suggestion_off.is_empty());
}

/// The owner's yes is for the address the question was about: the account's address changed
/// meanwhile, it does nothing (CodeRabbit on #3004).
#[test]
fn an_agents_dismissal_approved_for_one_address_does_nothing_for_another() {
    let (mut app, id, _) = setup();
    offer(&mut app);
    let (now, rx) = agent(&mut app, json!({"account": id, "forGood": true}));
    assert!(now.is_none() && app.asking.len() == 1);
    app.execute("account.edit", json!({"id": id, "email": "renamed@example.org"})).unwrap();
    assert!(super::wanted(&app, id), "still eligible under its new address");
    crate::agent_gate::answer(&mut app, true);
    assert_eq!(rx.try_recv().unwrap()["ok"], false);
    assert_eq!(app.google_suggestion.on_screen, Some(id));
    assert!(app.prefs().google_suggestion_off.is_empty());
}

/// Allowed Settings in advance or not, an agent's dismissal is the owner's to say yes to, every
/// time (fail-closed, #984).
#[test]
fn an_agent_allowed_settings_is_still_asked_before_dismissing() {
    use mailcraft_engine::agent::Class;
    let (mut app, id, _) = setup();
    offer(&mut app);
    let (now, rx) = agent_allowed(&mut app, json!({"account": id, "forGood": true}), vec![Class::Settings]);
    assert!(now.is_none(), "asked, not run: {now:?}");
    assert_eq!(app.asking.len(), 1);
    assert!(app.prefs().google_suggestion_off.is_empty());
    crate::agent_gate::answer(&mut app, true);
    assert_eq!(rx.try_recv().unwrap()["result"]["dismissed"], true);
    assert_eq!(app.prefs().google_suggestion_off, ["owner@example.org"]);
}

/// Switch when the account's settings can't be opened: the window stays, the reason is said, and
/// no tick is waiting for a switch that never started (James-Chapman on #3004).
#[test]
fn switch_keeps_the_window_when_the_settings_cant_be_opened() {
    let (mut app, id, asked) = setup();
    offer(&mut app);
    assert_eq!(app.google_suggestion.on_screen, Some(id));
    // (The settings won't open for an account without an address.)
    if let Some(a) = app.session.mailbox.accounts.iter_mut().find(|a| a.id == id) {
        a.email.clear();
    }
    super::switch(&mut app, id, true);
    assert!(app.dialog.is_none());
    assert_eq!(app.google_suggestion.on_screen, Some(id), "still there to try again");
    assert_eq!(app.google_suggestion.switching, None);
    assert!(app.status_msg.as_ref().is_some_and(|(s, _)| s.contains("account")), "the reason is said");
    assert!(app.prefs().google_suggestion_off.is_empty());
    assert!(asked.lock().unwrap().is_empty());
}
