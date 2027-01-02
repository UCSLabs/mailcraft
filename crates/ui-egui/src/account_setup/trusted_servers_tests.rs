// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Account Settings › other servers that receive the mail (#2198): shown for an account that takes
//! them, saved through `account.setTrustedServers`, and a name that isn't one keeps the page open.

use egui::Key;
use egui_kittest::Harness;
use mailcraft_engine::Session;

use super::*;
use crate::dialogs::Dialog;
use crate::forms::Form;
use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

/// A window with an IMAP account and a Microsoft account; their ids.
fn app() -> (MailApp, Id, Id) {
    let mut a = MailApp::new(Session::at(mailcraft_model::Mailbox::default(), NOW, 0), Services::default());
    a.autosave = false;
    a.session.driver.set_auto_sync(false);
    let add = |a: &mut MailApp, params: Value| a.session.run("account.add", &params).unwrap()["id"].as_u64().unwrap();
    let imap =
        add(&mut a, json!({"email": "ada@mail.example", "incoming": {"host": "imap.mail.example"}, "outgoing": {"host": "smtp.mail.example"}}));
    let graph = add(&mut a, json!({"email": "ada@contoso.example", "kind": "microsoft"}));
    (a, imap, graph)
}

fn kept(a: &MailApp, id: Id) -> Vec<String> {
    a.session.mailbox.account(id).unwrap().trusted_servers.clone()
}

#[test]
fn the_names_are_shown_and_saved() {
    let (mut a, imap, graph) = app();
    assert!(AccountSetup::open(&a, &json!({"id": graph})).unwrap().trusted_servers.is_none());
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    assert_eq!(w.trusted_servers.as_ref().unwrap().command(imap), None);
    w.trusted_servers.as_mut().unwrap().text = "Filter.Gateway.Example, relay.gateway.example".into();
    assert!(w.act(&mut a, Action::Go));
    assert_eq!(kept(&a, imap), ["filter.gateway.example", "relay.gateway.example"]);
    let w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    assert_eq!(w.trusted_servers.as_ref().unwrap().text, "filter.gateway.example, relay.gateway.example");
}

#[test]
fn a_name_that_isnt_one_keeps_the_page_open_and_saves_nothing() {
    let (mut a, imap, _) = app();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    w.name = "Renamed".into();
    w.trusted_servers.as_mut().unwrap().text = "not_a_server".into();
    assert!(!w.act(&mut a, Action::Go));
    assert!(w.error.contains("not_a_server"), "{}", w.error);
    assert!(kept(&a, imap).is_empty());
    assert_ne!(a.session.mailbox.account(imap).unwrap().display_name, "Renamed");
}

fn host(a: &MailApp, id: Id) -> String {
    a.session.mailbox.account(id).unwrap().incoming.as_ref().unwrap().host.clone()
}

#[test]
fn a_host_that_takes_no_servers_is_refused_before_anything_is_saved() {
    let (mut a, imap, _) = app();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    w.incoming.host = "outlook.office365.com".into();
    w.trusted_servers.as_mut().unwrap().text = "filter.gateway.example".into();
    assert!(!w.act(&mut a, Action::Go));
    assert!(!w.error.is_empty());
    assert_eq!(host(&a, imap), "imap.mail.example");
    assert!(kept(&a, imap).is_empty());
}

#[test]
fn a_list_for_the_old_host_is_refused_when_the_account_was_moved_elsewhere() {
    // The dialog opened at one incoming host; another caller then moved the account to a different
    // one (which cleared its list, #2198). The owner edits the list but not the host, so Save would
    // send the list and not the host, landing a list chosen for the old route on the new one. Save
    // must refuse before anything is written (#2198 review).
    let (mut a, imap, _) = app();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    a.session.run("account.edit", &json!({"id": imap, "incoming": {"host": "imap.elsewhere.example"}})).unwrap();
    w.name = "Renamed".into();
    w.trusted_servers.as_mut().unwrap().text = "filter.gateway.example".into();
    assert!(!w.act(&mut a, Action::Go), "Save is refused: {}", w.error);
    assert!(kept(&a, imap).is_empty(), "the list for the old host is not installed on the new one");
    assert_eq!(host(&a, imap), "imap.elsewhere.example", "the move stands; nothing half-applied");
    assert_ne!(a.session.mailbox.account(imap).unwrap().display_name, "Renamed", "no other field was saved");
}

#[test]
fn a_host_and_list_changed_together_land_the_list_on_the_shown_host() {
    // When the owner changes the host in the dialog too, Save sends the host, so the list lands on
    // the server the owner is looking at even though another caller had moved the account meanwhile.
    let (mut a, imap, _) = app();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    a.session.run("account.edit", &json!({"id": imap, "incoming": {"host": "imap.elsewhere.example"}})).unwrap();
    w.incoming.host = "imap.shown.example".into();
    w.trusted_servers.as_mut().unwrap().text = "filter.gateway.example".into();
    assert!(w.act(&mut a, Action::Go), "{}", w.error);
    assert_eq!(host(&a, imap), "imap.shown.example", "the host the owner set in the dialog is saved");
    assert_eq!(kept(&a, imap), ["filter.gateway.example"], "the list lands on the host shown");
}

#[test]
fn the_list_is_saved_when_the_live_host_is_unchanged() {
    // The ordinary case: nothing moved the account, so the list saves against the host shown.
    let (mut a, imap, _) = app();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    w.trusted_servers.as_mut().unwrap().text = "filter.gateway.example".into();
    assert!(w.act(&mut a, Action::Go), "{}", w.error);
    assert_eq!(kept(&a, imap), ["filter.gateway.example"]);
    assert_eq!(host(&a, imap), "imap.mail.example");
}

#[test]
fn clearing_the_list_is_allowed_even_when_the_account_was_moved_elsewhere() {
    // Clearing only withdraws trust, so it is safe on any route: the guard lets it through even when
    // another caller moved the account's incoming host while the page was open.
    let (mut a, imap, _) = app();
    a.session.run("account.setTrustedServers", &json!({"id": imap, "servers": ["filter.gateway.example"]})).unwrap();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    a.session.run("account.edit", &json!({"id": imap, "incoming": {"host": "imap.elsewhere.example"}})).unwrap();
    w.trusted_servers.as_mut().unwrap().text.clear();
    assert!(w.act(&mut a, Action::Go), "clearing is allowed: {}", w.error);
    assert!(kept(&a, imap).is_empty(), "the list is cleared");
    assert_eq!(host(&a, imap), "imap.elsewhere.example");
}

#[test]
fn the_names_can_be_cleared_as_the_host_changes() {
    let (mut a, imap, _) = app();
    a.session.run("account.setTrustedServers", &json!({"id": imap, "servers": ["filter.gateway.example"]})).unwrap();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    w.incoming.host = "outlook.office365.com".into();
    w.trusted_servers.as_mut().unwrap().text.clear();
    assert!(w.act(&mut a, Action::Go), "{}", w.error);
    assert_eq!(host(&a, imap), "outlook.office365.com");
    assert!(kept(&a, imap).is_empty());
}

#[test]
fn changing_the_host_warns_and_clears_the_names() {
    let (mut a, imap, _) = app();
    a.session.run("account.setTrustedServers", &json!({"id": imap, "servers": ["filter.gateway.example"]})).unwrap();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    // No warning while the incoming host is unchanged.
    assert!(!w.trusted_servers.as_ref().unwrap().will_clear(Some("imap.mail.example")));
    // A different incoming host, the names left as they are: the page warns they will be removed.
    w.incoming.host = "imap.other.example".into();
    let proposed = w.incoming.server().map(|server| server.host);
    assert!(w.trusted_servers.as_ref().unwrap().will_clear(proposed.as_deref()));
    // Saving the host-only edit clears them: account.edit does, and the field didn't change, so the
    // dialog sends no setTrustedServers to put them back.
    assert!(w.act(&mut a, Action::Go), "{}", w.error);
    assert_eq!(host(&a, imap), "imap.other.example");
    assert!(kept(&a, imap).is_empty());
}

#[test]
fn a_new_host_with_new_names_in_one_save_keeps_the_new_names() {
    let (mut a, imap, _) = app();
    a.session.run("account.setTrustedServers", &json!({"id": imap, "servers": ["old.gateway.example"]})).unwrap();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    w.incoming.host = "imap.other.example".into();
    w.trusted_servers.as_mut().unwrap().text = "new.gateway.example".into();
    // The names were retyped, so Save keeps them: no "they will be removed" warning, even though
    // the host changed.
    let proposed = w.incoming.server().map(|server| server.host);
    assert!(!w.trusted_servers.as_ref().unwrap().will_clear(proposed.as_deref()));
    // account.edit clears on the host change, then setTrustedServers stores the newly typed list.
    assert!(w.act(&mut a, Action::Go), "{}", w.error);
    assert_eq!(host(&a, imap), "imap.other.example");
    assert_eq!(kept(&a, imap), ["new.gateway.example"]);
}

#[test]
fn removing_the_incoming_host_warns_and_clears_the_names() {
    // Emptying the incoming host (Save accepts it for an existing account) also moves the route, so
    // the names are cleared; the warning must show even though there is no new host yet.
    let (mut a, imap, _) = app();
    a.session.run("account.setTrustedServers", &json!({"id": imap, "servers": ["filter.gateway.example"]})).unwrap();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    w.incoming.host.clear();
    let proposed = w.incoming.server().map(|server| server.host);
    assert!(w.trusted_servers.as_ref().unwrap().will_clear(proposed.as_deref()));
    assert!(w.act(&mut a, Action::Go), "{}", w.error);
    assert!(kept(&a, imap).is_empty());
}

#[test]
fn a_host_entered_after_the_account_was_cleared_to_local_saves_its_list() {
    // Another caller cleared both servers while the page was open, so the live account is now Local.
    // The owner enters an incoming host and a valid list: account.edit sends the host and the engine
    // makes the account Imap again, so the list fits. proposed() must read the kind from the servers
    // the page has, not keep the stale Local, which would wrongly reject this save (#2198 review).
    let (mut a, imap, _) = app();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    a.session.run("account.edit", &json!({"id": imap, "incoming": null, "outgoing": null})).unwrap();
    assert_eq!(a.session.mailbox.account(imap).unwrap().kind, mailcraft_model::AccountKind::Local, "the account was cleared to Local elsewhere");
    w.incoming.host = "imap.new.example".into();
    w.trusted_servers.as_mut().unwrap().text = "filter.gateway.example".into();
    assert!(w.act(&mut a, Action::Go), "the valid list saves once a host is entered: {}", w.error);
    assert_eq!(kept(&a, imap), ["filter.gateway.example"]);
    assert_eq!(host(&a, imap), "imap.new.example");
}

#[test]
fn a_list_is_refused_before_any_write_when_clearing_incoming_leaves_the_account_local() {
    // Another caller cleared both servers while the page was open, so the live account is Local. The
    // owner clears the incoming host in the form and leaves the outgoing server as it was shown, so
    // Save sends the cleared incoming but not the unchanged (stale) outgoing: account.edit keeps the
    // account Local. proposed() must read the kind from the servers account.edit ends with, not from
    // the stale outgoing the form still shows, or it would approve the list for a Local account and
    // let the display name be written before setTrustedServers refuses it (#2198 review).
    let (mut a, imap, _) = app();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    a.session.run("account.edit", &json!({"id": imap, "incoming": null, "outgoing": null})).unwrap();
    assert_eq!(a.session.mailbox.account(imap).unwrap().kind, mailcraft_model::AccountKind::Local, "the account was cleared to Local elsewhere");
    w.incoming.host.clear();
    w.name = "Renamed".into();
    w.trusted_servers.as_mut().unwrap().text = "filter.gateway.example".into();
    assert!(!w.act(&mut a, Action::Go), "Save is refused for a Local account: {}", w.error);
    assert!(kept(&a, imap).is_empty(), "no list is stored on a Local account");
    assert_ne!(a.session.mailbox.account(imap).unwrap().display_name, "Renamed", "refused before any write: the display name is unchanged");
}

#[test]
fn a_name_typed_many_times_is_sent_once() {
    let (mut a, imap, _) = app();
    let mut w = AccountSetup::open(&a, &json!({"id": imap})).unwrap();
    w.trusted_servers.as_mut().unwrap().text = "a.example, ".repeat(21);
    assert!(w.act(&mut a, Action::Go), "{}", w.error);
    assert_eq!(kept(&a, imap), ["a.example"]);
}

#[test]
fn enter_in_the_field_saves() {
    let (mut a, imap, _) = app();
    a.execute("ui.dialog", json!({"name": "account", "id": imap})).unwrap();
    let mut h = Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut MailApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        a,
    );
    h.run_steps(6);
    match h.state_mut().dialog.as_mut() {
        Some(Dialog::Form(Form::Account(w))) => w.trusted_servers.as_mut().unwrap().text = "filter.gateway.example".into(),
        _ => panic!("Account Settings isn't open"),
    }
    h.ctx.memory_mut(|m| m.request_focus(field_id(("account", "trustedServers"))));
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(5);
    assert!(h.state().dialog.is_none());
    assert_eq!(kept(h.state(), imap), ["filter.gateway.example"]);
}
