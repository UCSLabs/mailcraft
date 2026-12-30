// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Info in the card look, as the design has it: one account at a time, chosen above (or
//! with `ui.backstage`'s `account`) with Add account beside it, and its tiles as wide as the page
//! (up to the design's column) and as high as what they say, their buttons beside the text or,
//! in a narrow page, under it.

use egui::{Rect, Shape};
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::people_view::testing::{self, Window};

/// The explanation on an IMAP account's Account Settings tile.
const EXPLAINED: &str = "Its name, its servers and its sign-in. Removing it takes its mail off this computer; nothing on the server changes.";

/// The sample mailbox with an IMAP account beside its own, File › Info open, `width` wide.
fn info(width: f32) -> (Window, u64) {
    let mut w = testing::modern_window("view.mail");
    w.set_size(egui::vec2(width, 900.0));
    let app = w.state_mut();
    let _ = app.execute("ui.dismissReminder", json!({"all": true}));
    let imap =
        app.execute("account.add", json!({"email": "ada@imap.example", "incoming": {"host": "imap.example.org"}})).unwrap()["id"].as_u64().unwrap();
    app.execute("ui.backstage", json!({"value": true, "page": "info"})).unwrap();
    w.run_steps(4);
    (w, imap)
}

/// Where the text `text` is drawn, and in how many lines.
fn drawn(w: &Window, text: &str) -> Option<(Rect, usize)> {
    fn find(shapes: &[Shape], text: &str) -> Option<(Rect, usize)> {
        shapes.iter().find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == text => Some((t.galley.rect.translate(t.pos.to_vec2()), t.galley.rows.len())),
            Shape::Vec(v) => find(v, text),
            _ => None,
        })
    }
    let shapes: Vec<Shape> = w.output().shapes.iter().map(|c| c.shape.clone()).collect();
    find(&shapes, text)
}

#[test]
fn an_account_opens_info_on_it_and_one_that_is_not_there_is_refused() {
    let (mut w, imap) = info(1280.0);
    let app = w.state_mut();
    let first = crate::backstage::info_account(app).unwrap();
    assert_ne!(first, imap, "the first account until another is chosen");
    let answer = app.execute("ui.backstage", json!({"value": true, "account": imap})).unwrap();
    assert_eq!((answer["page"].as_str(), answer["account"].as_u64()), (Some("info"), Some(imap)));
    let refused = app.execute("ui.backstage", json!({"value": true, "account": 999_999})).unwrap_err();
    assert!(refused.contains("999999"), "{refused}");
    assert_eq!(crate::backstage::info_account(app), Some(imap), "nothing changed");
    // Once removed, the page is about the first account again.
    app.execute("account.remove", json!({"id": imap, "confirmed": true})).unwrap();
    assert_eq!(crate::backstage::info_account(app), Some(first));
}

/// What `ui.backstage` is asked for is checked first: a refusal opens nothing and keeps the
/// Options page. An Options page or an account opens File there though File is open already.
#[test]
fn a_destination_opens_file_and_a_refusal_changes_nothing() {
    let (mut w, imap) = info(1280.0);
    let app = w.state_mut();
    app.execute("ui.backstage", json!({"value": false})).unwrap();
    let section = app.ui.options_page.clone();
    assert!(app.execute("ui.backstage", json!({"section": "appearance", "account": 999_999})).is_err());
    assert!(!app.ui.backstage && app.ui.options_page == section, "nothing opened or chosen");
    assert!(app.execute("ui.backstage", json!({"section": "nowhere"})).is_err());
    assert!(!app.ui.backstage);
    // Open on Info, then asked for Mail's page of Options: Options, not closed.
    app.execute("ui.backstage", json!({"value": true})).unwrap();
    let answer = app.execute("ui.backstage", json!({"section": "mail"})).unwrap();
    assert_eq!((answer["value"].as_bool(), answer["page"].as_str(), answer["section"].as_str()), (Some(true), Some("options"), Some("mail")));
    let answer = app.execute("ui.backstage", json!({"account": imap})).unwrap();
    assert_eq!((answer["value"].as_bool(), answer["page"].as_str()), (Some(true), Some("info")));
    // Without a place to go it still opens and closes, and `value` says which.
    assert_eq!(app.execute("ui.backstage", json!({})).unwrap()["value"], false);
    assert_eq!(app.execute("ui.backstage", json!({"value": false, "section": "mail"})).unwrap()["value"], false);
}

/// The account chosen for File › Info belongs to the mailbox it was chosen in: another mailbox
/// opened in its place shows its own first account, though one there has the same number.
#[test]
fn the_account_chosen_for_info_stays_with_its_mailbox() {
    let (mut w, imap) = info(1280.0);
    let app = w.state_mut();
    app.execute("ui.backstage", json!({"value": true, "account": imap})).unwrap();
    assert_eq!(crate::backstage::info_account(app), Some(imap));
    let same = app.session.mailbox.clone();
    let first = same.accounts_in_order().first().map(|a| a.id);
    app.session.replace_mailbox(same, None);
    assert_eq!(crate::backstage::info_account(app), first, "a mailbox opened since: its first account");
}

#[test]
fn the_choice_of_account_lists_them_all_and_shows_the_one_picked() {
    let (mut w, imap) = info(1280.0);
    assert!(drawn(&w, EXPLAINED).is_none(), "the sample's own account first, on this device only");
    let at = w.state().hit.rect("infoAccount", crate::backstage::info_account(w.state()).unwrap()).expect("the choice").center();
    testing::click(&mut w, at, egui::PointerButton::Primary, 1);
    w.run_steps(3);
    w.get_by_label("ada@imap.example").click();
    w.run_steps(4);
    assert_eq!(w.state().ui.info_account, Some(imap));
    assert!(w.state().ui.backstage, "File stays open");
    assert!(drawn(&w, EXPLAINED).is_some(), "its tile says what its settings are");
    // Signatures (the tile's, not the row of File's column) goes to File's page of them.
    w.query_all_by_label("Signatures").max_by(|a, b| a.rect().min.x.total_cmp(&b.rect().min.x)).expect("the tile's button").click();
    w.run_steps(3);
    assert!(w.state().ui.backstage && w.state().ui.backstage_page == "signatures");
    w.state_mut().execute("ui.backstage", json!({"value": true, "page": "info"})).unwrap();
    w.run_steps(3);
    // Add account is beside the choice, and asks for the address.
    w.get_by_label("Add account").click();
    w.run_steps(3);
    assert_eq!(w.state().dialog.as_ref().map(|d| d.name()), Some("account"));
}

#[test]
fn a_tiles_buttons_are_beside_its_text_and_under_it_in_a_narrow_page() {
    for (width, beside) in [(1280.0, true), (860.0, false)] {
        let (mut w, imap) = info(width);
        w.state_mut().execute("ui.backstage", json!({"value": true, "account": imap})).unwrap();
        w.run_steps(4);
        let (text, lines) = drawn(&w, EXPLAINED).expect("the explanation");
        let (settings, remove) = (w.get_by_label("Settings").rect(), w.get_by_label("Remove").rect());
        assert!(settings.max.x < remove.min.x, "{width}: Settings {settings:?} before Remove {remove:?}");
        if beside {
            assert!(settings.min.x > text.max.x, "{width}: Settings {settings:?} right of {text:?}");
        } else {
            assert!(settings.min.y > text.max.y && lines > 1, "{width}: Settings {settings:?} under {text:?} in {lines} lines");
        }
        // The explanation's last line keeps the tile's room under it: nothing is cut or cramped.
        let rules = w.get_by_label("Manage Rules").rect();
        assert!(text.max.y.max(settings.max.y) + 16.0 + 14.0 <= rules.min.y, "{width}: {text:?} {settings:?} then {rules:?}");
    }
}

#[test]
fn the_tiles_grow_with_the_page_up_to_the_designs_column() {
    let right = |width: f32| {
        let (w, _) = info(width);
        w.get_by_label("Manage Rules").rect().max.x
    };
    let (narrow, wide, wider) = (right(900.0), right(1200.0), right(1800.0));
    assert!(wide > narrow + 200.0, "the tile grows with the page: {narrow} → {wide}");
    // Past the column the page centres it: its right edge moves by half the window's growth.
    assert!(wider - wide < 600.0 * 0.75, "it stops at the column: {wide} → {wider}");
}

#[test]
fn an_account_that_keeps_mail_offline_has_a_tile_with_its_controls() {
    let (mut w, imap) = info(1280.0);
    let app = w.state_mut();
    app.session.mailbox.account_mut(imap).unwrap().kind = mailcraft_model::AccountKind::Microsoft;
    app.execute("ui.backstage", json!({"value": true, "account": imap})).unwrap();
    w.run_steps(4);
    let settings = w.get_by_label("Settings").rect();
    let download = w.get_by_label_contains("Download messages in full").rect();
    assert!(download.min.y > settings.max.y + 16.0, "on a tile of its own under Account Settings: {download:?} {settings:?}");
    assert!(w.state().hit.rect("keepOffline", imap).is_some(), "and how far back it is kept");
}

/// An IMAP account keeps a window of its mail too (#653): its tile has how far back the mail is
/// kept, but not Download messages in full, which is for the accounts that fetch it whole in the
/// background.
#[test]
fn an_imap_account_has_a_tile_with_how_far_back_its_mail_is_kept() {
    let (mut w, imap) = info(1280.0);
    assert_eq!(w.state().session.mailbox.account(imap).unwrap().kind, mailcraft_model::AccountKind::Imap);
    w.state_mut().execute("ui.backstage", json!({"value": true, "account": imap})).unwrap();
    w.run_steps(4);
    assert!(drawn(&w, "Mail on This Computer").is_some(), "the tile");
    assert!(w.state().hit.rect("keepOffline", imap).is_some(), "how far back the mail is kept");
    assert!(w.query_by_label_contains("Download messages in full").is_none(), "not Download messages in full");
}
