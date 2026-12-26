// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Start MailCraft when I sign in (#1373): the system's list is the truth, a failed
//! change never shows as made, and what the owner turned off in Task Manager stays off. A host in
//! memory stands in for the registry.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::json;

use crate::sign_in_start::{Host, SignInStart};
use crate::{MailApp, Services, UiState};

#[derive(Default)]
struct List {
    state: Option<SignInStart>,
    refuse: bool,
    unreadable: bool,
    /// The system asks the owner first: a change isn't answered when it is made.
    asks: bool,
    /// The list is out of sight.
    unseen: bool,
    writes: usize,
}

struct Fake(Rc<RefCell<List>>);

impl Host for Fake {
    fn read(&self) -> Result<SignInStart, String> {
        if self.0.borrow().unreadable {
            return Err("access is denied".into());
        }
        Ok(self.0.borrow().state.unwrap_or(SignInStart::Off))
    }
    fn set(&self, on: bool) -> Result<SignInStart, String> {
        let mut list = self.0.borrow_mut();
        if list.refuse {
            return Err("access is denied".into());
        }
        list.writes += 1;
        if list.asks {
            list.state = Some(SignInStart::Asking);
            return Ok(SignInStart::Asking);
        }
        let state = if on { SignInStart::On } else { SignInStart::Off };
        list.state = Some(state);
        list.unseen = false;
        Ok(state)
    }
    fn unseen(&self) -> bool {
        self.0.borrow().unseen
    }
}

fn app_with(list: &Rc<RefCell<List>>) -> MailApp {
    let services = Services { sign_in_start: Some(Box::new(Fake(list.clone()))), ..Services::default() };
    let mut app = MailApp::new(mailcraft_engine::Session::new(mailcraft_model::Mailbox::default()), services);
    app.session.driver.set_auto_sync(false);
    app.autosave = false;
    app
}

#[test]
fn turning_it_on_and_off_changes_the_list_and_says_what_it_reads_back() {
    let list = Rc::new(RefCell::new(List::default()));
    let mut app = app_with(&list);
    let on = app.execute("ui.startAtLogin", json!({"value": true})).unwrap();
    assert_eq!(on, json!({"value": true, "state": "on"}));
    assert_eq!(list.borrow().state, Some(SignInStart::On));
    // A toggle turns it off again.
    assert_eq!(app.execute("ui.startAtLogin", json!({})).unwrap()["value"], false);
    assert_eq!(list.borrow().state, Some(SignInStart::Off));
    for junk in [json!(null), json!(1), json!("true"), json!([]), json!({})] {
        assert!(app.execute("ui.startAtLogin", json!({"value": junk})).is_err());
    }
    assert_eq!(list.borrow().writes, 2);
}

#[test]
fn a_toggle_is_refused_while_the_list_cant_be_read() {
    let list = Rc::new(RefCell::new(List { state: Some(SignInStart::On), unreadable: true, ..List::default() }));
    let mut app = app_with(&list);
    let err = app.execute("ui.startAtLogin", json!({})).unwrap_err();
    assert!(err.contains("access is denied"), "{err}");
    assert_eq!((list.borrow().state, list.borrow().writes), (Some(SignInStart::On), 0));
    // Told which way, it needs no reading.
    assert_eq!(app.execute("ui.startAtLogin", json!({"value": false})).unwrap()["value"], false);
}

#[test]
fn a_refused_change_is_said_and_never_shows_as_on() {
    let list = Rc::new(RefCell::new(List { refuse: true, ..List::default() }));
    let mut app = app_with(&list);
    let err = app.execute("ui.startAtLogin", json!({"value": true})).unwrap_err();
    assert!(err.contains("access is denied"), "{err}");
    let said = app.status_msg.clone().map(|(text, _)| text).unwrap_or_default();
    assert!(said.contains("access is denied"), "{said}");
    assert_eq!(app.sign_in_start_state(crate::now_ms()), Some(Ok(SignInStart::Off)));
    // Said in File › Options too, which has no status bar, until a change goes through.
    assert_eq!(app.sign_in_start_failed, Some(true));
    list.borrow_mut().refuse = false;
    app.execute("ui.startAtLogin", json!({"value": true})).unwrap();
    assert_eq!(app.sign_in_start_failed, None);
}

#[test]
fn nothing_puts_the_entry_back_once_mailcrafts_data_is_removed() {
    let list = Rc::new(RefCell::new(List::default()));
    let mut app = app_with(&list);
    app.data_removed = true;
    assert!(app.execute("ui.startAtLogin", json!({"value": true})).is_err());
    assert_eq!(list.borrow().writes, 0);
}

#[test]
fn what_task_manager_turned_off_is_shown_and_never_turned_back_on() {
    let list = Rc::new(RefCell::new(List { state: Some(SignInStart::TurnedOffBySystem), ..List::default() }));
    let mut app = app_with(&list);
    assert_eq!(app.sign_in_start_state(crate::now_ms()), Some(Ok(SignInStart::TurnedOffBySystem)));
    let err = app.execute("ui.startAtLogin", json!({"value": true})).unwrap_err();
    assert!(err.to_lowercase().contains("turned off in"), "{err}");
    // A toggle reads it as off, so it asks to turn it on: refused the same way.
    assert!(app.execute("ui.startAtLogin", json!({})).is_err());
    assert_eq!(list.borrow().writes, 0);
    assert_eq!(list.borrow().state, Some(SignInStart::TurnedOffBySystem));
    // Taking the entry out altogether is the owner's to do.
    assert_eq!(app.execute("ui.startAtLogin", json!({"value": false})).unwrap()["value"], false);
}

#[test]
fn the_list_is_read_again_so_a_change_made_elsewhere_shows() {
    let list = Rc::new(RefCell::new(List::default()));
    let mut app = app_with(&list);
    assert_eq!(app.sign_in_start_state(1_000.0), Some(Ok(SignInStart::Off)));
    list.borrow_mut().state = Some(SignInStart::TurnedOffBySystem);
    // A moment later the reading stands; a little after that it is read again.
    assert_eq!(app.sign_in_start_state(1_500.0), Some(Ok(SignInStart::Off)));
    assert_eq!(app.sign_in_start_state(4_000.0), Some(Ok(SignInStart::TurnedOffBySystem)));
    // A clock that went back reads again rather than trust an old reading.
    list.borrow_mut().state = Some(SignInStart::On);
    assert_eq!(app.sign_in_start_state(10.0), Some(Ok(SignInStart::On)));
}

#[test]
fn without_a_host_it_is_neither_offered_nor_run() {
    let mut app = MailApp::new(mailcraft_engine::Session::new(mailcraft_model::Mailbox::default()), Services::default());
    assert_eq!(app.sign_in_start_state(crate::now_ms()), None);
    assert!(app.execute("ui.startAtLogin", json!({"value": true})).is_err());
    assert_eq!(app.forget_sign_in_start(), None);
}

#[test]
fn old_settings_load_with_the_option_off_and_nothing_of_it_is_saved() {
    let old: UiState = serde_json::from_value(json!({"theme": "dark", "closeToTray": false})).unwrap();
    let saved = serde_json::to_value(&old).unwrap();
    assert!(saved.get("startAtLogin").is_none() && saved.get("backgroundStart").is_none());
    let app = MailApp::new(mailcraft_engine::Session::new(mailcraft_model::Mailbox::default()), Services::default());
    assert!(!app.background_start);
    assert!(!app.keeps_tray_icon());
}

#[test]
fn a_start_in_the_tray_has_its_icon_there_with_close_to_tray_off() {
    let mut app = MailApp::new(mailcraft_engine::Session::new(mailcraft_model::Mailbox::default()), Services::default());
    app.background_start = true;
    assert!(!app.ui.close_to_tray);
    assert!(app.keeps_tray_icon());
}

#[test]
fn removing_mailcrafts_data_takes_the_entry_out_and_says_when_it_could_not() {
    let list = Rc::new(RefCell::new(List { state: Some(SignInStart::On), ..List::default() }));
    let mut app = app_with(&list);
    assert_eq!(app.forget_sign_in_start(), None);
    assert_eq!(list.borrow().state, Some(SignInStart::Off));
    let refused = Rc::new(RefCell::new(List { state: Some(SignInStart::TurnedOffBySystem), refuse: true, ..List::default() }));
    let mut app = app_with(&refused);
    assert_eq!(app.forget_sign_in_start().as_deref(), Some("access is denied"));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_checkbox_is_drawn_again_without_waiting_for_input() {
    let list = Rc::new(RefCell::new(List::default()));
    let mut harness = egui_kittest::Harness::new_ui_state(|ui, app: &mut MailApp| crate::sign_in_start::option(app, ui), app_with(&list));
    harness.run_steps(4);
    let wakes = harness.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    assert!(wakes <= std::time::Duration::from_millis(2_100), "{wakes:?}");
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_checkbox_shows_the_list_in_light_and_dark() {
    use egui_kittest::kittest::Queryable as _;
    for theme in ["light", "dark"] {
        let list = Rc::new(RefCell::new(List::default()));
        let mut app = app_with(&list);
        app.execute("ui.theme", json!({"value": theme})).unwrap();
        app.execute("ui.backstage", json!({"value": true, "page": "options"})).unwrap();
        let mut harness = egui_kittest::Harness::builder()
            .with_accessibility_check(false)
            .allow_missing_glyphs()
            .with_size(egui::vec2(1280.0, 800.0))
            .with_step_dt(1.0 / 60.0)
            .build_ui_state(
                |ui, app: &mut MailApp| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        harness.run_steps(4);
        // A click injected through the control channel ticks nothing.
        harness.state_mut().driven = true;
        harness.get_by_label("Start MailCraft when I sign in").click();
        harness.run_steps(4);
        assert_eq!((list.borrow().state, list.borrow().writes), (None, 0), "an injected click changes nothing");
        harness.state_mut().driven = false;
        harness.get_by_label("Start MailCraft when I sign in").click();
        harness.run_steps(4);
        assert_eq!(list.borrow().state, Some(SignInStart::On));
        if let Ok(dir) = std::env::var("MAILCRAFT_SHOTS_DIR") {
            harness.render().unwrap().save(std::path::Path::new(&dir).join(format!("sign-in-start-on-{theme}.png"))).unwrap();
        }
        // Turned off in Task Manager meanwhile: shown so, and the box can't turn it back on.
        list.borrow_mut().state = Some(SignInStart::TurnedOffBySystem);
        harness.state_mut().sign_in_start_seen = None;
        harness.run_steps(4);
        harness.get_by_label_contains("Turn MailCraft on there to start it when you sign in.");
        if let Ok(dir) = std::env::var("MAILCRAFT_SHOTS_DIR") {
            harness.render().unwrap().save(std::path::Path::new(&dir).join(format!("sign-in-start-turned-off-{theme}.png"))).unwrap();
        }
        harness.get_by_label("Start MailCraft when I sign in").click();
        harness.run_steps(4);
        assert_eq!(list.borrow().state, Some(SignInStart::TurnedOffBySystem));
        assert_eq!(list.borrow().writes, 1);
    }
}

#[test]
fn a_question_brings_a_hidden_window_back() {
    let mut app = MailApp::new(mailcraft_engine::Session::new(mailcraft_model::Mailbox::default()), Services::default());
    assert!(!app.waits_for_owner());
    app.execute("ui.dialog", json!({"name": "about"})).unwrap();
    assert!(app.waits_for_owner());
}

#[test]
fn an_agents_question_brings_a_hidden_window_back() {
    let list = Rc::new(RefCell::new(List::default()));
    let mut app = app_with(&list);
    let (request, _answer) = crate::ControlRequest::new("engine.execute", json!({"command": "ui.startAtLogin", "params": {"value": true}}));
    let request = request.from_agent(Vec::new());
    let _ = crate::agent_gate::screen(&mut app, &request, &[mailcraft_engine::agent::Class::Settings]);
    assert!(app.dialog.is_none() && !app.asking.is_empty(), "asked, not run");
    assert!(app.waits_for_owner());
    assert_eq!(list.borrow().writes, 0);
}

#[test]
fn an_agents_toggle_is_the_change_it_was_asked_about() {
    use crate::control::{ControlRequest, Outcome, handle};
    // However the toggle is put: through `engine.execute` or by its own name, with no value, a
    // null one, or no parameters at all.
    for (method, params) in [
        ("engine.execute", json!({"command": "ui.startAtLogin", "params": {}})),
        ("engine.execute", json!({"command": "ui.startAtLogin", "params": {"value": null}})),
        ("ui.startAtLogin", json!({})),
        ("ui.startAtLogin", json!(null)),
        ("ui.startAtLogin", json!([])),
    ] {
        let list = Rc::new(RefCell::new(List { state: Some(SignInStart::On), ..List::default() }));
        let mut app = app_with(&list);
        let (req, _rx) = ControlRequest::new(method, params.clone());
        let out = handle(&mut app, &egui::Context::default(), &req.from_agent(Vec::new()));
        assert!(matches!(out, Outcome::Pending), "{method} {params}");
        assert_eq!(app.asking.front().unwrap().params["value"], false, "asked as turning it off: {method} {params}");
        // Another window turns it off meanwhile: the owner's Yes doesn't turn it back on.
        list.borrow_mut().state = Some(SignInStart::Off);
        crate::agent_gate::answer(&mut app, true);
        assert_eq!(list.borrow().state, Some(SignInStart::Off), "{method} {params}");

        // While the list can't be read a toggle has no direction: refused, and nobody is asked.
        list.borrow_mut().unreadable = true;
        let (req, _rx) = ControlRequest::new(method, params.clone());
        let out = handle(&mut app, &egui::Context::default(), &req.from_agent(Vec::new()));
        assert!(matches!(out, Outcome::Done(ref v) if v["ok"] == false), "{method} {params}");
        assert!(app.asking.is_empty());
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_change_the_system_takes_its_time_over_is_neither_on_nor_failed_until_it_answers() {
    for (want, answer, failed) in [
        (true, SignInStart::On, None),
        (true, SignInStart::Off, Some(true)),
        (false, SignInStart::Off, None),
        (false, SignInStart::On, Some(false)),
        (false, SignInStart::TurnedOffBySystem, Some(false)),
    ] {
        let list = Rc::new(RefCell::new(List { asks: true, ..List::default() }));
        let mut app = app_with(&list);
        let said = app.execute("ui.startAtLogin", json!({"value": want})).unwrap();
        assert_eq!(said, json!({"value": false, "state": "asking"}));
        assert_eq!(app.sign_in_start_failed, None);
        // Which way a toggle would go isn't known yet.
        assert!(app.execute("ui.startAtLogin", json!({})).is_err());
        assert_eq!(list.borrow().writes, 1);
        let now = crate::now_ms();
        assert_eq!(app.sign_in_start_state(now + 5_000.0), Some(Ok(SignInStart::Asking)));
        assert_eq!(app.sign_in_start_failed, None);
        list.borrow_mut().state = Some(answer);
        assert_eq!(app.sign_in_start_state(now + 6_000.0), Some(Ok(answer)));
        assert_eq!(app.sign_in_start_failed, failed, "{want} {answer:?}");
    }
}

#[test]
fn an_agents_toggle_is_refused_while_the_system_hasnt_answered() {
    use crate::control::{ControlRequest, Outcome, handle};
    let list = Rc::new(RefCell::new(List { state: Some(SignInStart::Asking), ..List::default() }));
    let mut app = app_with(&list);
    let (req, _rx) = ControlRequest::new("ui.startAtLogin", json!({}));
    let out = handle(&mut app, &egui::Context::default(), &req.from_agent(Vec::new()));
    assert!(matches!(out, Outcome::Done(ref v) if v["ok"] == false));
    assert!(app.asking.is_empty());
}

#[test]
fn nothing_is_erased_while_the_system_may_yet_start_mailcraft() {
    let list = Rc::new(RefCell::new(List { state: Some(SignInStart::Asking), asks: true, ..List::default() }));
    let mut app = app_with(&list);
    assert!(app.forget_sign_in_start().is_some());
    assert!(app.starts_at_sign_in());
    list.borrow_mut().asks = false;
    assert_eq!(app.forget_sign_in_start(), None);
    assert!(!app.starts_at_sign_in());
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_row_says_that_the_system_is_being_waited_for() {
    use egui_kittest::kittest::Queryable as _;
    let list = Rc::new(RefCell::new(List { state: Some(SignInStart::Asking), ..List::default() }));
    let mut harness = egui_kittest::Harness::new_ui_state(|ui, app: &mut MailApp| crate::sign_in_start::option(app, ui), app_with(&list));
    harness.run_steps(4);
    harness.get_by_label_contains("Waiting for the system to say");
    harness.get_by_label("Start MailCraft when I sign in").click();
    harness.run_steps(4);
    assert_eq!(list.borrow().writes, 0);
    let wakes = harness.output().viewport_output.values().map(|v| v.repaint_delay).min().unwrap();
    assert!(wakes <= std::time::Duration::from_millis(350), "{wakes:?}");
}

#[test]
fn removing_mailcrafts_data_asks_for_the_entrys_removal_when_the_list_is_out_of_sight() {
    for unseen in [true, false] {
        let list = Rc::new(RefCell::new(List { unseen, ..List::default() }));
        let mut app = app_with(&list);
        assert_eq!(app.forget_sign_in_start(), None);
        assert_eq!(app.forget_sign_in_start(), None);
        assert_eq!(list.borrow().writes, usize::from(unseen), "once, and not at all for a list seen to be empty");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_reading_that_fails_meanwhile_leaves_the_change_waited_for() {
    let list = Rc::new(RefCell::new(List { asks: true, ..List::default() }));
    let mut app = app_with(&list);
    app.execute("ui.startAtLogin", json!({"value": true})).unwrap();
    let now = crate::now_ms();
    list.borrow_mut().unreadable = true;
    assert!(app.sign_in_start_state(now + 5_000.0).is_some_and(|state| state.is_err()));
    assert_eq!(app.sign_in_start_failed, None, "an unreadable list doesn't say it failed");
    list.borrow_mut().unreadable = false;
    list.borrow_mut().state = Some(SignInStart::On);
    assert_eq!(app.sign_in_start_state(now + 10_000.0), Some(Ok(SignInStart::On)));
    assert_eq!(app.sign_in_start_failed, None);
}

/// A system that answers a moment after the change is asked.
struct Late(Rc<RefCell<List>>);

impl Host for Late {
    fn read(&self) -> Result<SignInStart, String> {
        Ok(self.0.borrow().state.unwrap_or(SignInStart::Off))
    }
    fn set(&self, _: bool) -> Result<SignInStart, String> {
        self.0.borrow_mut().state = Some(SignInStart::Asking);
        Ok(SignInStart::Asking)
    }
    fn answer(&self, _: std::time::Duration) -> Result<SignInStart, String> {
        self.0.borrow_mut().state = Some(SignInStart::Off);
        self.read()
    }
}

#[test]
fn removing_mailcrafts_data_waits_for_the_systems_answer() {
    let list = Rc::new(RefCell::new(List { state: Some(SignInStart::On), ..List::default() }));
    let services = Services { sign_in_start: Some(Box::new(Late(list.clone()))), ..Services::default() };
    let mut app = MailApp::new(mailcraft_engine::Session::new(mailcraft_model::Mailbox::default()), services);
    assert_eq!(app.forget_sign_in_start(), None);
    assert!(!app.starts_at_sign_in());
}

/// A host whose removal leaves the entry as it was: on, or turned off by the system.
struct Stays(SignInStart);

impl Host for Stays {
    fn read(&self) -> Result<SignInStart, String> {
        Ok(self.0)
    }
    fn set(&self, _: bool) -> Result<SignInStart, String> {
        Ok(SignInStart::Asking)
    }
}

#[test]
fn an_entry_left_in_the_list_after_its_removal_is_reported() {
    for left in [SignInStart::On, SignInStart::TurnedOffBySystem] {
        let services = Services { sign_in_start: Some(Box::new(Stays(left))), ..Services::default() };
        let mut app = MailApp::new(mailcraft_engine::Session::new(mailcraft_model::Mailbox::default()), services);
        assert_eq!(app.forget_sign_in_start().as_deref(), Some("it is still on the list"), "{left:?}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_failed_change_is_no_longer_said_once_something_else_makes_the_list_as_asked() {
    // Adding failed; then another program adds the entry.
    let list = Rc::new(RefCell::new(List { refuse: true, ..List::default() }));
    let mut app = app_with(&list);
    assert!(app.execute("ui.startAtLogin", json!({"value": true})).is_err());
    assert_eq!(app.sign_in_start_failed, Some(true));
    let now = crate::now_ms();
    list.borrow_mut().state = Some(SignInStart::On);
    assert_eq!(app.sign_in_start_state(now + 60_000.0), Some(Ok(SignInStart::On)));
    assert_eq!(app.sign_in_start_failed, None);

    // Removing failed; the system turning the entry off leaves it in the list, taking it out doesn't.
    let list = Rc::new(RefCell::new(List { state: Some(SignInStart::On), refuse: true, ..List::default() }));
    let mut app = app_with(&list);
    assert!(app.execute("ui.startAtLogin", json!({"value": false})).is_err());
    assert_eq!(app.sign_in_start_failed, Some(false));
    list.borrow_mut().state = Some(SignInStart::TurnedOffBySystem);
    assert_eq!(app.sign_in_start_state(now + 60_000.0), Some(Ok(SignInStart::TurnedOffBySystem)));
    assert_eq!(app.sign_in_start_failed, Some(false));
    list.borrow_mut().state = Some(SignInStart::Off);
    assert_eq!(app.sign_in_start_state(now + 120_000.0), Some(Ok(SignInStart::Off)));
    assert_eq!(app.sign_in_start_failed, None);
}

#[test]
fn the_tray_icon_says_how_many_accounts_wait_for_a_sign_in() {
    assert_eq!(crate::menubar::tray_tooltip(0), "MailCraft");
    assert_eq!(crate::menubar::tray_tooltip(1), "MailCraft: 1 account waits for you to sign in");
    assert_eq!(crate::menubar::tray_tooltip(3), "MailCraft: 3 accounts wait for you to sign in");
}

/// The line under the ticked box says which accounts wait for a sign-in after every start: a JMAP
/// account always, and any account with a server while sign-ins aren't remembered.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_option_says_when_accounts_will_wait_for_a_sign_in() {
    use egui_kittest::kittest::Queryable as _;
    use mailcraft_model::{Account, AccountKind};
    for (kind, remembers, said) in [
        (AccountKind::Imap, true, false),
        (AccountKind::Imap, false, true),
        (AccountKind::Microsoft, false, true),
        (AccountKind::Exchange, true, false),
        (AccountKind::Exchange, false, true),
        (AccountKind::Jmap, true, true),
        (AccountKind::Local, false, false),
    ] {
        let list = Rc::new(RefCell::new(List { state: Some(SignInStart::On), ..List::default() }));
        let mut app = app_with(&list);
        app.ui.remember_sign_in = remembers;
        app.session.mailbox.add_account(Account { kind, email: "avery@example.org".into(), ..Default::default() });
        let mut harness = egui_kittest::Harness::new_ui_state(|ui, app: &mut MailApp| crate::sign_in_start::option(app, ui), app);
        harness.run_steps(2);
        let line = harness.query_by_label_contains("only once you have signed in to them");
        assert_eq!(line.is_some(), said, "{kind:?}, remembered: {remembers}");
    }
}
