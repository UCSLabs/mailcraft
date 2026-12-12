// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Forward on an item of a public folder: the dialog stays shut (the folder is only read
//! here), and the command's own refusal is said instead of a silent nothing (#1270 review).
//! Forward on one of the owner's own still opens the dialog. No file, server or wall clock.

use mailcraft_engine::Session;
use mailcraft_model::{AccountKind, Calendar, Event, Origin, PUBLIC_GROUP};
use serde_json::json;

use crate::{MailApp, Services};

const NOW: i64 = 1_791_993_600;

fn app() -> MailApp {
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    a.autosave = false;
    a.session.driver.set_auto_sync(false);
    a
}

/// Forward on a public folder's appointment is refused as a command is, with the reason the
/// engine gives; the dialog that can't open leaves no half-step behind.
#[test]
fn forwarding_an_item_of_a_public_folder_says_why_instead_of_nothing() {
    let mut a = app();
    let mb = &mut a.session.mailbox;
    let account = mb.accounts[0].id;
    // (Public folders live under an Exchange server account, as the sample's becomes here.)
    mb.account_mut(account).unwrap().kind = AccountKind::Exchange;
    mb.calendars.push(Calendar {
        id: 4_100,
        name: "Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.events.insert(
        905,
        std::sync::Arc::new(Event {
            id: 905,
            calendar: 4_100,
            title: "Summer break".into(),
            origin: Origin { account, id: "ev-break".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    a.session.run("calendar.select", &json!({"items": [{"id": 905}]})).expect("the public item is selected");
    // The appointment form's Forward button runs the command with the item alone.
    let refused = a.run("calendar.forward", json!({"id": 905}));
    assert!(refused.as_ref().is_err_and(|e| e.contains("public folder")), "{refused:?}");
    assert!(a.dialog.is_none(), "no forward dialog opens for a public item: {refused:?}");
}

/// The fall-through that says the refusal touches nothing else: with the dialog openable, the
/// command still ends in the dialog and nothing is sent.
#[test]
fn forwarding_one_of_the_owner_s_own_still_opens_the_dialog() {
    let mut a = app();
    let event = a.session.mailbox.events.values().find(|e| e.recurrence.is_none()).expect("fixture: the sample has an appointment of its own").id;
    a.session.run("calendar.select", &json!({"items": [{"id": event}]})).expect("the stand-up is selected");
    let answer = a.run("calendar.forward", json!({"id": event}));
    assert_eq!(answer.as_ref().ok().and_then(|said| said.get("pending")).and_then(|p| p.as_str()), Some("forwardMeeting"), "{answer:?}");
    assert!(a.dialog.is_some(), "the dialog opens as it did");
}
