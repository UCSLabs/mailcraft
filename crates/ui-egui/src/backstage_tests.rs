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
    let buttons: Vec<_> = h.query_all_by_label("Change").collect();
    buttons[1].click();
    h.run_steps(2);
    assert!(egui::Popup::is_any_open(&h.ctx));
    h.get_by_label("RemoteBook").click();
    h.run_steps(2);
    assert_eq!(h.state().session.mailbox.default_contact_folder(), Some(600));
}
