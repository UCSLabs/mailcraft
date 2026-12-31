// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Info in the card look, as the design has it: one account at a time, chosen above (or
//! with `ui.backstage`'s `account`), Add account beside the heading, and its tiles as wide as the page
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
    // Add account asks for the address.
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

/// Add account is about none of the accounts: it is on the heading's line, at the far end of the
/// column, and the choice of account takes the whole width under it.
#[test]
fn add_account_is_on_the_headings_line_and_the_choice_takes_the_width() {
    let (w, _) = info(1280.0);
    let first = crate::backstage::info_account(w.state()).unwrap();
    let (add, heading) = (w.get_by_label("Add account").rect(), w.get_by_label("Account information").rect());
    let choice = w.state().hit.rect("infoAccount", first).expect("the choice");
    assert!((add.center().y - heading.center().y).abs() < 4.0 && add.min.x > heading.max.x, "{heading:?} {add:?}");
    assert!((add.height() - 30.0).abs() < 0.5, "as high as the other buttons: {add:?}");
    assert!((add.max.x - choice.max.x).abs() < 1.0 && choice.min.y > add.max.y, "{add:?} {choice:?}");
}

/// Set as default is one of the account's buttons, beside Settings and Remove; the account that is
/// the default says so instead.
#[test]
fn set_as_default_is_a_button_of_the_accounts_tile() {
    let (mut w, imap) = info(1280.0);
    // (One that can send, or it can't be the default.)
    let account = w.state_mut().session.mailbox.account_mut(imap).unwrap();
    account.outgoing = account.incoming.clone();
    w.state_mut().execute("ui.backstage", json!({"value": true, "account": imap})).unwrap();
    w.run_steps(4);
    let rect = |label: &str| w.get_by_role_and_label(egui::accesskit::Role::Button, label).rect();
    let (settings, default, remove) = (rect("Settings"), rect("Set as default"), rect("Remove"));
    assert!(settings.max.x < default.min.x && default.max.x < remove.min.x, "{settings:?} {default:?} {remove:?}");
    assert!((settings.center().y - default.center().y).abs() < 0.5);
    assert!(w.query_by_label("Default account").is_none());
    w.get_by_label("Set as default").click();
    w.run_steps(4);
    assert_eq!(w.state().session.mailbox.default_account().map(|a| a.id), Some(imap));
    assert!(w.query_by_label("Set as default").is_none() && w.query_by_label("Default account").is_some());
    // The buttons beside it still do what they say.
    w.get_by_label("Settings").click();
    w.run_steps(3);
    assert_eq!(w.state().dialog.as_ref().map(|d| d.name()), Some("account"));
}

/// The plain buttons on File's pages: outlined and 30 high in the card look, with the keyboard's
/// outline; egui's own elsewhere.
#[test]
fn files_plain_buttons_are_the_card_looks() {
    let (mut w, _) = info(1280.0);
    w.state_mut().execute("ui.backstage", json!({"value": true, "page": "about"})).unwrap();
    w.run_steps(4);
    let button = w.get_by_label("Show Contributors").rect();
    assert!((button.height() - 30.0).abs() < 0.5, "{button:?}");
    let t = crate::theme::Tokens::get(w.state().ctx.as_ref().unwrap());
    let ringed = |w: &Window| {
        w.output().shapes.iter().any(|c| matches!(&c.shape, Shape::Rect(r) if (r.rect.min - button.min).length() < 1.0 && r.stroke.color == t.accent))
    };
    assert!(!ringed(&w));
    w.get_by_label("Show Contributors").focus();
    w.run_steps(2);
    assert!(ringed(&w), "it has the keyboard");
    w.state_mut().execute("ui.theme", json!({"value": "light"})).unwrap();
    w.run_steps(4);
    assert!(w.get_by_label("Show Contributors").rect().height() < 29.0, "as it was in the other themes");
}

/// The names of Options' pages are all in the catalogue, so that each can be translated.
#[test]
fn the_options_pages_names_are_in_the_catalogue() {
    let catalogue = include_str!("../../i18n/po/messages.pot").replace("\r\n", "\n");
    for (_, label, _) in crate::backstage::OPTION_PAGES {
        assert!(catalogue.contains(&format!("\nmsgid \"{label}\"\n")), "{label}");
    }
}

/// A field with a button beside it is as high as the button, on one line with it.
#[test]
fn a_field_is_as_high_as_the_button_beside_it() {
    /// (The words of one's own are offered where the system checks spelling.)
    struct NoWords;
    impl crate::spelling::HostChecker for NoWords {
        fn locales(&self) -> Vec<String> {
            Vec::new()
        }
        fn check(&self, _: &str, _: &str) -> Option<Vec<std::ops::Range<usize>>> {
            None
        }
        fn suggest(&self, _: &str, _: &str) -> Vec<String> {
            Vec::new()
        }
    }
    let (mut w, _) = info(1280.0);
    w.state_mut().services.spelling = Some(Box::new(NoWords));
    w.state_mut().execute("ui.backstage", json!({"value": true, "page": "options", "section": "language"})).unwrap();
    w.run_steps(4);
    let add = w.get_by_label("Add").rect();
    let fields = w.query_all_by_role(egui::accesskit::Role::TextInput).map(|n| n.rect());
    let field = fields.filter(|r| r.max.x <= add.min.x).max_by(|a, b| a.min.y.total_cmp(&b.min.y)).expect("the field for new words");
    assert!((field.center().y - add.center().y).abs() < 1.0 && (field.height() - add.height()).abs() < 1.0, "{field:?} {add:?}");
}
