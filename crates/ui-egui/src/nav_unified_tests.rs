// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! All Accounts at the top of the folder pane (#625): only with two accounts, and a click on All
//! Inboxes lists every account's Inbox, its row the one highlighted.

use super::tests::window;
use super::*;

fn click(harness: &mut egui_kittest::Harness<'static, MailApp>, pos: Pos2) {
    harness.event(egui::Event::PointerMoved(pos));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        harness.step();
    }
    harness.run_steps(2);
}

#[test]
fn all_accounts_shows_with_two_accounts_and_all_inboxes_lists_both() {
    let mut harness = window();
    // One account: no All Accounts.
    assert!(harness.state().hit.rect("folderHeading", ALL_ACCOUNTS).is_none());
    let work = harness.state_mut().session.mailbox.add_account(mailcraft_model::Account {
        name: "Work".into(),
        email: "me@work.example".into(),
        ..Default::default()
    });
    let work_inbox = harness.state().session.mailbox.folder_of_kind(work, FolderKind::Inbox).unwrap();
    let m = mailcraft_model::Message { folder: work_inbox, subject: "From work".into(), date: 1_791_990_000, ..Default::default() };
    harness.state_mut().session.mailbox.add_message(m).unwrap();
    harness.run_steps(3);
    let heading = harness.state().hit.rect("folderHeading", ALL_ACCOUNTS).expect("All Accounts with two accounts");
    let mine = harness.state().session.mailbox.accounts.first().unwrap().id;
    assert!(heading.max.y <= harness.state().hit.rect("folderHeading", mine).unwrap().min.y, "at the top");
    // All Inboxes is its first row.
    let row = harness.state().hit.rect("unifiedFolder", 0).unwrap();
    click(&mut harness, row.center());
    let app = harness.state_mut();
    assert_eq!(mailcraft_engine::unified::of(&app.session), Some(FolderKind::Inbox));
    let rows = app.session.rows();
    let accounts: std::collections::HashSet<Id> = rows.iter().filter_map(|r| app.session.mailbox.message(r.id)).map(|m| m.account).collect();
    assert_eq!(accounts.len(), 2, "both accounts' mail in one list");
    assert_eq!(app.title_stem(), "All Inboxes");
}

/// View › Layout turns All Accounts off: it leaves the pane, and the list it stood for goes back to
/// that folder on its own. On until then, and the choice is saved with the settings.
#[test]
fn all_accounts_is_turned_off_from_the_view_tab() {
    let mut harness = window();
    harness.state_mut().session.mailbox.add_account(mailcraft_model::Account {
        name: "Work".into(),
        email: "me@work.example".into(),
        ..Default::default()
    });
    harness.run_steps(3);
    assert!(harness.state().ui.show_all_accounts);
    assert!(harness.state().hit.rect("folderHeading", ALL_ACCOUNTS).is_some());
    harness.state_mut().execute("view.allAccounts", serde_json::json!({"kind": "inbox"})).unwrap();
    assert!(mailcraft_engine::unified::of(&harness.state().session).is_some());

    harness.state_mut().execute("ui.showAllAccounts", serde_json::json!({"value": false})).unwrap();
    harness.run_steps(3);
    assert!(harness.state().hit.rect("folderHeading", ALL_ACCOUNTS).is_none());
    assert!(harness.state().hit.rect("unifiedFolder", 0).is_none());
    assert!(mailcraft_engine::unified::of(&harness.state().session).is_none(), "back on an account's own folder");
    assert_eq!(serde_json::to_value(harness.state().prefs()).unwrap()["showAllAccounts"], false);

    // Without `value` it turns over.
    harness.state_mut().execute("ui.showAllAccounts", serde_json::json!({})).unwrap();
    harness.run_steps(3);
    assert!(harness.state().hit.rect("folderHeading", ALL_ACCOUNTS).is_some());
}

/// Without Favorites the pin sits on the All Accounts heading and keeps All Accounts at the top
/// while the folders under it scroll (#2359).
#[test]
fn the_pin_keeps_all_accounts_in_view_when_there_are_no_favorites() {
    let mut harness = window();
    {
        let mb = &mut harness.state_mut().session.mailbox;
        mb.add_account(mailcraft_model::Account { name: "Work".into(), email: "me@work.example".into(), ..Default::default() });
        let ids: Vec<Id> = mb.folders.iter().map(|f| f.id).collect();
        for id in ids {
            mb.folder_mut(id).unwrap().favorite = false;
        }
        mb.search_favorites.clear();
    }
    // A pane too short for its folders.
    harness.set_size(egui::vec2(1280.0, 400.0));
    harness.run_steps(3);
    assert!(harness.state().hit.rect("folderHeading", FAVORITES).is_none(), "no Favorites heading");
    let all = harness.state().hit.rect("folderHeading", ALL_ACCOUNTS).unwrap();
    let pin = harness.state().hit.rect("favoritesPin", 0).expect("the pin is on All Accounts");
    assert!(all.contains(pin.center()), "{all:?} {pin:?}");
    click(&mut harness, pin.center());
    assert!(harness.state().ui.pin_favorites);

    let mine = harness.state().session.mailbox.accounts.first().unwrap().id;
    let heading = harness.state().hit.rect("folderHeading", mine).unwrap();
    harness.event(egui::Event::PointerMoved(heading.center()));
    harness.step();
    harness.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: vec2(0.0, -3.0 * ROW_H),
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Unknown,
    });
    harness.run_steps(3);
    let scrolled = harness.state().hit.rect("folderHeading", mine).unwrap();
    assert!(scrolled.min.y < heading.min.y - ROW_H, "the folders scrolled: {heading:?} -> {scrolled:?}");
    assert_eq!(harness.state().hit.rect("folderHeading", ALL_ACCOUNTS).unwrap(), all, "All Accounts stayed");
}

/// Empty Folder is greyed over every account's Deleted Items (#625): the ribbon can't say whose;
/// a folder's own menu names it, and the command empties a named folder.
#[test]
fn empty_folder_is_greyed_over_all_deleted_items() {
    let mut harness = window();
    let app = harness.state_mut();
    app.session.mailbox.add_account(mailcraft_model::Account { name: "Work".into(), email: "me@work.example".into(), ..Default::default() });
    app.execute("view.allAccounts", serde_json::json!({"kind": "deleted"})).unwrap();
    assert!(!app.enabled("folder.empty"));
    // Nothing is filled in for it: run without a folder, it refuses.
    assert!(app.execute("folder.empty", serde_json::json!({})).is_err());
}
