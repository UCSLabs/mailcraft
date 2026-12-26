// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The search box of File › Options (#3167).

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use mailcraft_engine::Session;
use serde_json::json;

use crate::options_find::Finder;
use crate::{MailApp, Services};

/// A computer that shows desktop alerts.
struct Alerts;

impl crate::alerts::AlertHost for Alerts {
    fn show(&self, _: &crate::alerts::DesktopAlert) -> Result<(), String> {
        Ok(())
    }
}

/// A computer with one spelling dictionary.
struct Speller;

impl mailcraft_spell::HostChecker for Speller {
    fn locales(&self) -> Vec<String> {
        vec!["it-IT".into()]
    }

    fn check(&self, _: &str, _: &str) -> Option<Vec<std::ops::Range<usize>>> {
        None
    }

    fn suggest(&self, _: &str, _: &str) -> Vec<String> {
        Vec::new()
    }
}

/// Stand-ins for what the computer may have: a setting is on the page only where its service is,
/// so without them it would never be looked for here (malard on #3237).
fn services() -> Services {
    Services {
        alert: Some(Box::new(Alerts)),
        spelling: Some(Box::new(Speller)),
        attachment_preview: Some(crate::attachment_preview::Host { pdf: true, images: true, render: Box::new(|_| std::sync::mpsc::channel().1) }),
        ..Services::default()
    }
}

fn options() -> Harness<'static, MailApp> {
    let now = 1_791_993_600;
    let mut session = Session::at(mailcraft_engine::sample::mailbox(now, 0), now, 0);
    // (A Microsoft account, for the settings only one has.)
    if let Some(account) = session.mailbox.accounts.first_mut() {
        account.oauth = Some(mailcraft_model::OAuth { provider: mailcraft_model::OAuthProvider::Microsoft, ..Default::default() });
    }
    let mut app = MailApp::new(session, services());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let mut w = Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut MailApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    w.run_steps(4);
    let _ = w.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    open(&mut w);
    w
}

fn open(w: &mut Harness<'_, MailApp>) {
    w.state_mut().execute("ui.backstage", json!({"value": true, "page": "options"})).unwrap();
    w.run_steps(4);
}

/// Types into whatever has the keyboard, as the owner does.
fn type_in(w: &mut Harness<'_, MailApp>, text: &str) {
    w.event(egui::Event::Text(text.into()));
    w.run_steps(4);
}

fn clear(w: &mut Harness<'_, MailApp>) {
    w.get_by_role_and_label(Role::Button, "Clear").click();
    w.run_steps(4);
}

/// The names of the settings on the page that have one for a screen reader.
fn settings(w: &Harness<'_, MailApp>) -> Vec<String> {
    [Role::CheckBox, Role::ComboBox]
        .into_iter()
        .flat_map(|role| w.query_all_by_role(role).filter_map(|node| node.accesskit_node().label()).collect::<Vec<_>>())
        .filter(|name| !name.is_empty())
        .collect()
}

#[test]
fn typing_at_once_finds_a_setting_by_another_word_for_it() {
    let mut w = options();
    let all = settings(&w).len();
    type_in(&mut w, "Trackpad");
    assert_eq!(settings(&w), ["Swipe to the left", "Swipe to the right"]);
    assert!(w.query_by_label("Mail").is_some(), "its section's heading");
    assert!(w.query_by_label("General").is_none(), "no heading without a setting");
    clear(&mut w);
    assert_eq!(settings(&w).len(), all);
    type_in(&mut w, "week");
    assert!(w.query_by_label("Calendar").is_some(), "the box kept the keyboard");
}

#[test]
fn every_setting_is_found_by_its_own_label() {
    let mut w = options();
    let names = settings(&w);
    assert!(names.len() > 15, "{names:?}");
    for name in names {
        type_in(&mut w, &name);
        assert!(settings(&w).contains(&name), "{name}");
        clear(&mut w);
    }
}

/// malard on #3237: the settings that are there only with their service are on the page here, so
/// that the test above looks for them too.
#[test]
fn the_settings_that_wait_for_a_service_are_looked_for_too() {
    let names = settings(&options());
    for name in [
        "Hide names and subjects in desktop alerts and window titles",
        "Default spelling language",
        "Preview attachments with local PdfCraft and PhotoCraft",
        "Show the Favorites from Outlook in the folder pane",
    ] {
        assert!(names.iter().any(|n| n == name), "{name}: {names:?}");
    }
}

/// malard on #3237: Turkish `İkinci` is two characters in lower case, and wasn't found by `ikinci`.
#[test]
fn case_and_accents_dont_count_and_a_word_is_found_by_any_part_of_it() {
    let found = |typed: &str, label: &str| Finder::new(typed).matches(&[label]);
    assert!(found("ikinci", "İkinci saat dilimi"));
    assert!(found("İKİNCİ", "İkinci saat dilimi"));
    assert!(found("menu epingle", "Menu épinglé"));
    assert!(found("mail", "S/MIME, Webmail"));
    assert!(found("s/mime", "An S/MIME certificate"));
    assert!(found("会議", "明日の会議"));
    assert!(!found("議会", "明日の会議"));
    assert!(!found("ikinci saatler", "İkinci saat dilimi"));
    assert!(found("…", "anything"), "nothing but punctuation asks for nothing");
}

/// A setting drawn without asking the search stays on the page here.
#[test]
fn a_search_that_matches_nothing_says_so_and_leaves_no_setting() {
    let mut w = options();
    type_in(&mut w, "zzqx");
    assert!(w.query_by_label("No options match \"zzqx\".").is_some());
    for role in [Role::CheckBox, Role::ComboBox, Role::RadioButton] {
        assert_eq!(w.query_all_by_role(role).count(), 0, "{role:?}");
    }
}

#[test]
fn escape_empties_the_box_then_closes_the_page() {
    let mut w = options();
    type_in(&mut w, "swipe");
    w.key_press(egui::Key::Escape);
    w.run_steps(4);
    assert!(w.state().ui.backstage);
    assert!(settings(&w).len() > 15);
    w.key_press(egui::Key::Escape);
    w.run_steps(4);
    assert!(!w.state().ui.backstage);
}

#[test]
fn options_opens_with_the_box_empty() {
    let mut w = options();
    type_in(&mut w, "swipe");
    w.state_mut().execute("ui.backstage", json!({"value": false})).unwrap();
    w.run_steps(4);
    open(&mut w);
    assert!(settings(&w).len() > 15);
}
