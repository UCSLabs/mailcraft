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

/// The Public Folders dialog for an account that can't have any stays shut — and the command's
/// own refusal is said, not a pending dialog that never opened (#1270 review).
#[test]
fn the_public_folders_dialog_for_an_account_that_cannot_have_any_says_why() {
    let mut a = app();
    let ews = mailcraft_model::EwsServer { url: "https://exchange.example.org/EWS/Exchange.asmx".into(), ..Default::default() };
    let exchange = a.session.mailbox.accounts[0].id;
    {
        let owner = a.session.mailbox.account_mut(exchange).unwrap();
        owner.kind = AccountKind::Exchange;
        owner.ews = Some(ews);
    }
    let local = a.session.run("account.add", &json!({"email": "plain@example.org"})).unwrap()["id"].as_u64().unwrap();
    let refused = a.run("publicFolders.list", json!({"account": local}));
    assert!(refused.is_err(), "the engine's refusal comes back: {refused:?}");
    assert!(a.dialog.is_none(), "and no dialog opened for another account");
    let opens = a.run("publicFolders.list", json!({"account": exchange}));
    assert_eq!(opens.unwrap()["pending"], "publicFolders", "an account that can show public folders still gets the dialog");
}

/// A named account that names nothing — null, zero, text — is refused here as the command
/// itself refuses it: the dialog must not open under some other account on a bad name. The
/// first eligible account is taken as default only when no account is named at all (#1270
/// review round 40).
#[test]
fn the_public_folders_dialog_refuses_a_bad_account_instead_of_defaulting() {
    let mut a = app();
    let ews = mailcraft_model::EwsServer { url: "https://exchange.example.org/EWS/Exchange.asmx".into(), ..Default::default() };
    let exchange = a.session.mailbox.accounts[0].id;
    {
        let owner = a.session.mailbox.account_mut(exchange).unwrap();
        owner.kind = AccountKind::Exchange;
        owner.ews = Some(ews);
    }
    for bad in [serde_json::Value::Null, json!(0), json!("one")] {
        let params = json!({"account": bad});
        assert!(crate::dialogs::Dialog::open("publicFolders", &a, &params).is_none(), "an account named {bad} names nothing");
        let refused = a.run("publicFolders.list", params);
        assert!(refused.is_err(), "and the command path refuses too: {refused:?}");
        assert!(a.dialog.is_none(), "no dialog opened under another account for {bad}");
    }
    let opens = a.run("publicFolders.list", json!({}));
    assert_eq!(opens.unwrap()["pending"], "publicFolders", "with none named at all the first eligible account is taken");
    match &a.dialog {
        Some(crate::dialogs::Dialog::PublicFolders { account, .. }) => assert_eq!(*account, exchange),
        other => panic!("the dialog opens under the default account, got: {}", other.is_some()),
    }
}

#[test]
fn a_refused_forward_keeps_a_changed_form_open() {
    let mut w = crate::people_view::testing::window("view.people");
    {
        let a = w.state_mut();
        let mb = &mut a.session.mailbox;
        let account = mb.accounts[0].id;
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
    }
    w.state_mut().execute("ui.dialog", json!({"name": "contact"})).expect("the contact form opens");
    w.run_steps(3);
    crate::people_view::testing::text(&mut w, "Ada");
    assert!(
        matches!(&w.state().dialog, Some(crate::dialogs::Dialog::Form(form)) if form.name() == "contact" && form.changed()),
        "the form must have unsaved changes before the command"
    );
    let refused = w.state_mut().run("calendar.forward", json!({"id": 905}));
    assert!(refused.is_err(), "the engine refusal is still reported: {refused:?}");
    assert!(
        matches!(&w.state().dialog, Some(crate::dialogs::Dialog::Form(form)) if form.name() == "contact" && form.changed()),
        "the refused forward must leave the changed form open: {refused:?}"
    );
}

/// A Forward that cannot open its dialog must not replace an unsaved form with `None`: the
/// command's refusal is said, and the owner's changes stay in the form.
#[test]
fn forwarding_a_public_item_leaves_an_unsaved_form_open() {
    let mut a = app();
    let mb = &mut a.session.mailbox;
    let account = mb.accounts[0].id;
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
    let mut w = crate::people_view::testing::window_on(mb.clone(), "view.people");
    w.state_mut().session.driver.set_auto_sync(false);
    w.state_mut().execute("ui.dialog", json!({"name": "contact"})).unwrap();
    w.run_steps(3);
    crate::people_view::testing::text(&mut w, "Ada");
    assert!(matches!(&w.state().dialog, Some(crate::dialogs::Dialog::Form(form)) if form.changed()), "the form is changed");
    w.state_mut().session.run("calendar.select", &json!({"items": [{"id": 905}]})).unwrap();
    let refused = w.state_mut().run("calendar.forward", json!({"id": 905}));
    assert!(refused.as_ref().is_err_and(|e| e.contains("public folder")), "{refused:?}");
    assert!(
        matches!(&w.state().dialog, Some(crate::dialogs::Dialog::Form(form)) if form.changed()),
        "the form stays: open={}",
        w.state().dialog.is_some()
    );
}

/// So with the Public Folders dialog for an account that can't have any (CodeRabbit on #3184).
#[test]
fn the_public_folders_dialog_that_stays_shut_leaves_an_unsaved_form_open() {
    let mut a = app();
    let ews = mailcraft_model::EwsServer { url: "https://exchange.example.org/EWS/Exchange.asmx".into(), ..Default::default() };
    let mb = &mut a.session.mailbox;
    let exchange = mb.accounts[0].id;
    {
        let owner = mb.account_mut(exchange).unwrap();
        owner.kind = AccountKind::Exchange;
        owner.ews = Some(ews);
    }
    let mut w = crate::people_view::testing::window_on(mb.clone(), "view.people");
    w.state_mut().session.driver.set_auto_sync(false);
    let local = w.state_mut().session.run("account.add", &json!({"email": "plain@example.org"})).unwrap()["id"].as_u64().unwrap();
    w.state_mut().execute("ui.dialog", json!({"name": "contact"})).unwrap();
    w.run_steps(3);
    crate::people_view::testing::text(&mut w, "Ada");
    let refused = w.state_mut().run("publicFolders.list", json!({"account": local}));
    assert!(refused.is_err(), "the engine's refusal comes back: {refused:?}");
    assert!(matches!(&w.state().dialog, Some(crate::dialogs::Dialog::Form(form)) if form.changed()), "the form stays");
}

/// An unchanged dialog is not an unsaved form: the old close-and-say path still applies, so the
/// owner sees the command's refusal in a box instead of leaving the old dialog over it.
#[test]
fn forwarding_a_public_item_still_says_the_refusal_over_an_unchanged_dialog() {
    let mut a = app();
    let mb = &mut a.session.mailbox;
    let account = mb.accounts[0].id;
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
    let mut w = crate::people_view::testing::window_on(mb.clone(), "view.people");
    w.state_mut().session.driver.set_auto_sync(false);
    w.state_mut().execute("ui.dialog", json!({"name": "goToDate"})).unwrap();
    w.run_steps(3);
    assert!(matches!(w.state().dialog, Some(crate::dialogs::Dialog::GoToDate { .. })));
    w.state_mut().by_hand = true;
    w.state_mut().session.run("calendar.select", &json!({"items": [{"id": 905}]})).unwrap();
    let refused = w.state_mut().run("calendar.forward", json!({"id": 905}));
    assert!(refused.as_ref().is_err_and(|e| e.contains("public folder")), "{refused:?}");
    w.run_steps(3);
    assert!(matches!(w.state().dialog, Some(crate::dialogs::Dialog::Refused { .. })), "the refusal is visible: open={}", w.state().dialog.is_some());
}
