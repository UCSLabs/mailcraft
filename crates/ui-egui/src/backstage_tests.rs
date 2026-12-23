// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use egui_kittest::kittest::Queryable as _;
use mailcraft_engine::Session;
use mailcraft_model::contact_sync::ContactFolder;
use mailcraft_model::{Calendar, Rights};

use super::dav_section;
use crate::theme::Tokens;
use crate::{MailApp, Services};

const NOW: i64 = 1_791_993_600;

fn test_app() -> MailApp {
    let session = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0);
    let mut a = MailApp::new(session, Services::default());
    a.autosave = false;
    a.session.dav_enabled = true;
    a
}

#[test]
fn dav_section_compact_default_calendar_and_contacts_pickers() {
    let mut a = test_app();
    let account_id = a.session.mailbox.accounts[0].id;
    a.session.mailbox.calendars.clear();
    a.session.mailbox.calendars.push(Calendar { id: 500, name: "WorkCal".into(), rights: Rights::from_read_only(false), ..Calendar::default() });
    a.session.mailbox.calendars.push(Calendar { id: 501, name: "HomeCal".into(), rights: Rights::from_read_only(false), ..Calendar::default() });
    a.session.mailbox.contact_folders.push(ContactFolder {
        id: 600,
        account: account_id,
        name: "RemoteBook".into(),
        writable: true,
        ..ContactFolder::default()
    });
    let _ = a.execute("calendar.setDefault", serde_json::json!({"calendar": 500}));
    let _ = a.execute("contacts.setDefault", serde_json::json!({"folder": 0}));

    let ui_fn = |ui: &mut egui::Ui, app: &mut MailApp| {
        let ctx = ui.ctx().clone();
        app.logic(&ctx);
        let t = Tokens::get(&ctx);
        dav_section(app, ui, &t);
    };
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(640.0, 480.0))
        .with_accessibility_check(false)
        .allow_missing_glyphs()
        .build_ui_state(ui_fn, a);

    // Two Change buttons are rendered (one for Default calendar, one for Default contacts).
    let buttons: Vec<_> = h.query_all_by_label("Change").collect();
    assert_eq!(buttons.len(), 2);

    // Open the first Change menu (Default calendar) and select HomeCal.
    buttons[0].click();
    h.run_steps(2);
    assert!(egui::Popup::is_any_open(&h.ctx));
    h.get_by_label("HomeCal").click();
    h.run_steps(2);
    assert_eq!(h.state().session.mailbox.default_calendar(), Some(501));

    // Open the second Change menu (Default contacts) and select RemoteBook.
    let owner = h.state().session.mailbox.accounts[0].email.clone();
    let remote_label = format!("RemoteBook ({owner})");
    // ...
    let buttons: Vec<_> = h.query_all_by_label("Change").collect();
    buttons[1].click();
    h.run_steps(2);
    assert!(egui::Popup::is_any_open(&h.ctx));
    h.get_by_label(remote_label.as_str()).click();
    h.run_steps(2);
    assert_eq!(h.state().session.mailbox.default_contact_folder(), Some(600));
}

#[test]
fn dav_section_shows_automatic_when_unset_or_invalid_and_distinguishes_some_zero() {
    let mut a = test_app();
    let account_id = a.session.mailbox.accounts[0].id;
    a.session.mailbox.calendars.clear();
    a.session.mailbox.calendars.push(Calendar { id: 500, name: "WorkCal".into(), rights: Rights::from_read_only(false), ..Calendar::default() });
    a.session.mailbox.calendars.push(Calendar { id: 501, name: "HomeCal".into(), rights: Rights::from_read_only(false), ..Calendar::default() });
    a.session.mailbox.contact_folders.push(ContactFolder {
        id: 600,
        account: account_id,
        name: "RemoteBook".into(),
        writable: true,
        ..ContactFolder::default()
    });
    // Neither default_calendar_id nor default_contact_folder_id is set -> both show Automatic (...).
    a.session.mailbox.default_calendar_id = None;
    a.session.mailbox.default_contact_folder_id = None;

    let ui_fn = |ui: &mut egui::Ui, app: &mut MailApp| {
        let ctx = ui.ctx().clone();
        app.logic(&ctx);
        let t = Tokens::get(&ctx);
        dav_section(app, ui, &t);
    };
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(640.0, 480.0))
        .with_accessibility_check(false)
        .allow_missing_glyphs()
        .build_ui_state(ui_fn, a);

    let buttons: Vec<_> = h.query_all_by_label("Change").collect();
    buttons[0].click();
    h.run_steps(2);
    assert!(h.query_by_label_contains("Automatic (").is_some());
    // Close popup and set explicit Some(0) for contacts.
    h.get_by_label_contains("Automatic (").click();
    h.run_steps(2);
    h.state_mut().execute("contacts.setDefault", serde_json::json!({"folder": 0})).unwrap();
    h.run_steps(2);
    let buttons: Vec<_> = h.query_all_by_label("Change").collect();
    buttons[1].click();
    h.run_steps(2);
    // "On this computer" is selectable and distinct from "Automatic (...)".
    assert!(h.query_by_label("On this computer").is_some());
    assert!(h.query_by_label_contains("Automatic (").is_some());
}

#[test]
fn dav_section_shows_standalone_dav_card_and_automatic_contacts_handles_err_account() {
    let mut session = Session::at(mailcraft_model::Mailbox::with_local_account("", ""), NOW, 0);
    session.dav_enabled = true;
    let mut a = MailApp::new(session, Services::default());
    a.autosave = false;
    let dav_id = a
        .execute("account.davAdd", serde_json::json!({"name": "NextcloudDAV", "calendarHomes": ["https://dav.example.org/cal/"], "username": "ada"}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    // Add a Microsoft account with no main contact folder yet -> automatic_contact_folder returns Err(ms_id).
    let ms_id = a.session.mailbox.add_account(mailcraft_model::Account {
        kind: mailcraft_model::AccountKind::Exchange,
        email: "ms@example.org".into(),
        ..Default::default()
    });
    a.session.mailbox.contact_folders.push(ContactFolder {
        id: 600,
        account: dav_id,
        name: "NCBook".into(),
        writable: true,
        ..ContactFolder::default()
    });
    // Set explicit Some(0) and active shown_folder in People; Automatic label must still show `ms@example.org`, not "On this computer".
    a.session.mailbox.default_contact_folder_id = Some(0);
    a.session.view.people_folder = Some(600);

    let ui_fn = |ui: &mut egui::Ui, app: &mut MailApp| {
        let ctx = ui.ctx().clone();
        app.logic(&ctx);
        let t = Tokens::get(&ctx);
        dav_section(app, ui, &t);
    };
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(640.0, 480.0))
        .with_accessibility_check(false)
        .allow_missing_glyphs()
        .build_ui_state(ui_fn, a);

    // W2.1.1: Standalone DAV card Settings/Remove buttons are rendered in File > Info.
    assert!(h.query_by_label("Settings").is_some(), "standalone DAV card must be visible in File > Info");

    // W2.1.5: Automatic (...) for contacts shows `ms@example.org` (Err(ms_id)), not "On this computer".
    let buttons: Vec<_> = h.query_all_by_label("Change").collect();
    assert!(!buttons.is_empty());
    buttons.last().unwrap().click();
    h.run_steps(2);
    let _ = ms_id;
    assert!(h.query_by_label("Automatic (ms@example.org)").is_some());
}

#[test]
fn dav_section_hides_settings_button_when_dav_disabled() {
    let mut a = test_app();
    let _dav_id = a
        .execute("account.davAdd", serde_json::json!({"name": "NextcloudDAV", "calendarHomes": ["https://dav.example.org/cal/"], "username": "ada"}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    a.session.dav_enabled = false;

    let ui_fn = |ui: &mut egui::Ui, app: &mut MailApp| {
        let ctx = ui.ctx().clone();
        app.logic(&ctx);
        let t = Tokens::get(&ctx);
        dav_section(app, ui, &t);
    };
    let h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(640.0, 480.0))
        .with_accessibility_check(false)
        .allow_missing_glyphs()
        .build_ui_state(ui_fn, a);

    assert!(h.query_by_label("Remove").is_some());
    assert!(h.query_by_label("Settings").is_none());
}

#[test]
fn dav_section_shows_default_contacts_when_only_local_exists_and_automatic_is_remote_account() {
    let mut a = test_app();
    // Add a Microsoft account with no main contact folder yet -> automatic_contact_folder returns Err(ms_id),
    // while editable_contact_folders only contains "On this computer" (len == 1).
    let _ms_id = a.session.mailbox.add_account(mailcraft_model::Account {
        kind: mailcraft_model::AccountKind::Exchange,
        email: "ms@example.org".into(),
        ..Default::default()
    });
    assert_eq!(crate::dav_settings::editable_contact_folders(&a).len(), 1);
    assert!(mailcraft_engine::cmd::contacts_remote::automatic_contact_folder(&a.session).is_err());

    let ui_fn = |ui: &mut egui::Ui, app: &mut MailApp| {
        let ctx = ui.ctx().clone();
        app.logic(&ctx);
        let t = Tokens::get(&ctx);
        dav_section(app, ui, &t);
    };
    let mut h = egui_kittest::Harness::builder()
        .with_size(egui::vec2(640.0, 480.0))
        .with_accessibility_check(false)
        .allow_missing_glyphs()
        .build_ui_state(ui_fn, a);

    assert!(h.query_by_label("Change").is_some(), "Default contacts card must stay visible");
    h.get_by_label("Change").click();
    h.run_steps(2);
    assert!(h.query_by_label("Automatic (ms@example.org)").is_some());
    h.get_by_label("On this computer").click();
    h.run_steps(2);
    assert_eq!(h.state().session.mailbox.default_contact_folder_id, Some(0));
}
