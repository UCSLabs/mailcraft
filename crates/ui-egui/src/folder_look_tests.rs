// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Folder Properties › Customization in the window, and what the folder pane draws of it.

use egui_kittest::kittest::Queryable;
use mailcraft_model::{FolderIcon, FolderIconColor, FolderKind, Id, Rgb};
use serde_json::json;

use crate::dialogs::Dialog;
use crate::folder_properties::Tab;
use crate::people_view::testing::{self, Window};

/// The sample mailbox in Mail, its first Inbox's Properties open on Customization.
fn window() -> (Window, Id, Id) {
    let mut w = testing::window_on(mailcraft_engine::sample::mailbox(testing::now(), 0), "view.mail");
    let _ = w.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    let account = w.state().session.mailbox.accounts[0].id;
    let inbox = w.state().session.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    w.state_mut().run("folder.properties", json!({"id": inbox})).unwrap();
    w.run_steps(3);
    click(&mut w, "Customization");
    (w, account, inbox)
}

fn click(w: &mut Window, label: &str) {
    w.get_by_label(label).click();
    w.run_steps(4);
}

fn look(w: &Window, id: Id) -> (Option<FolderIcon>, FolderIconColor) {
    w.state().session.mailbox.folder(id).map(|f| (f.icon, f.icon_color)).unwrap()
}

fn custom(w: &mut Window) -> &mut super::FolderLook {
    match w.state_mut().dialog.as_mut() {
        Some(Dialog::FolderProperties(d)) => d.look.as_mut().unwrap(),
        _ => panic!("Folder Properties isn't open"),
    }
}

#[test]
fn an_icon_is_picked_and_goes_back_to_the_automatic_one() {
    let (mut w, _, inbox) = window();
    assert_eq!(look(&w, inbox), (None, FolderIconColor::Account));
    click(&mut w, "Star");
    assert_eq!(look(&w, inbox).0, Some(FolderIcon::Star));
    click(&mut w, "Choose it by the folder's name");
    assert_eq!(look(&w, inbox).0, None);
    click(&mut w, "Choose it by the folder's name");
    assert_eq!(look(&w, inbox).0, Some(FolderIcon::Inbox), "off: the one shown is kept");
}

#[test]
fn the_colour_is_the_accounts_the_texts_or_any() {
    let (mut w, _, inbox) = window();
    click(&mut w, "Black or white");
    assert_eq!(look(&w, inbox).1, FolderIconColor::Text);
    click(&mut w, "Custom");
    assert!(matches!(look(&w, inbox).1, FolderIconColor::Custom(_)));
    (custom(&mut w).custom, custom(&mut w).waiting) = (egui::Color32::from_rgb(1, 2, 3), true);
    w.run_steps(2);
    assert_eq!(look(&w, inbox).1, FolderIconColor::Custom(Rgb(1, 2, 3)));
    click(&mut w, "The account's colour");
    assert_eq!(look(&w, inbox).1, FolderIconColor::Account);
}

/// Another colour given while the tab is open (an agent, Undo) is the one Custom stands for, in the
/// swatch and in the field; what is being typed or dragged stays.
#[test]
fn a_colour_changed_elsewhere_is_taken_up() {
    let (mut w, _, inbox) = window();
    let give = |w: &mut Window, color: &str| {
        w.state_mut().execute("folder.setIcon", json!({"id": inbox, "color": color})).unwrap();
        w.run_steps(2);
    };
    give(&mut w, "#010203");
    assert_eq!((custom(&mut w).custom, custom(&mut w).hex.as_str()), (egui::Color32::from_rgb(1, 2, 3), "#010203"));
    give(&mut w, "text");
    click(&mut w, "Custom");
    assert_eq!(look(&w, inbox).1, FolderIconColor::Custom(Rgb(1, 2, 3)), "not the one it began with");
    // Typing: the digits so far stay, and the field says the colour once it is left.
    w.get_by_role_and_label(egui::accesskit::Role::TextInput, "Custom color").focus();
    w.run_steps(2);
    custom(&mut w).hex = "#0A".into();
    give(&mut w, "#040506");
    assert_eq!((custom(&mut w).custom, custom(&mut w).hex.as_str()), (egui::Color32::from_rgb(4, 5, 6), "#0A"));
    click(&mut w, "Star");
    assert_eq!(custom(&mut w).hex, "#040506");
    assert_eq!(look(&w, inbox).1, FolderIconColor::Custom(Rgb(4, 5, 6)));
}

/// Types `text` in the colour's field over what it holds, a character at a time, and stays in it.
fn type_colour(w: &mut Window, text: &str) {
    w.get_by_role_and_label(egui::accesskit::Role::TextInput, "Custom color").focus();
    w.run_steps(2);
    w.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    w.run_steps(2);
    for c in text.chars() {
        w.event(egui::Event::Text(c.to_string()));
        w.run_steps(2);
    }
}

/// Six digits go by three on their way, which stand for a colour too: only the six are given to the
/// folder, in one change, so one Undo takes them back.
#[test]
fn six_digits_typed_are_one_change() {
    for text in ["#2E8B57", "2e8b57"] {
        let (mut w, _, inbox) = window();
        type_colour(&mut w, &text[..text.len() - 1]);
        assert_eq!(look(&w, inbox).1, FolderIconColor::Account, "{text}: nothing yet");
        w.event(egui::Event::Text(text[text.len() - 1..].into()));
        w.run_steps(2);
        assert_eq!(look(&w, inbox).1, FolderIconColor::Custom(Rgb(0x2E, 0x8B, 0x57)), "{text}");
        w.state_mut().execute("edit.undo", json!({})).unwrap();
        assert_eq!(look(&w, inbox).1, FolderIconColor::Account, "{text}: one Undo");
    }
}

/// Three digits count once the field is left, for another choice in the dialog or with Close; in one
/// change as well. Leaving it for another colour gives that one alone.
#[test]
fn three_digits_count_once_the_field_is_left() {
    for leave in ["Icon", "Custom", "Close"] {
        let (mut w, _, inbox) = window();
        type_colour(&mut w, "#2E8");
        assert_eq!(look(&w, inbox).1, FolderIconColor::Account, "{leave}: still typing");
        click(&mut w, leave);
        assert_eq!(look(&w, inbox).1, FolderIconColor::Custom(Rgb(0x22, 0xEE, 0x88)), "{leave}");
        if leave != "Close" {
            assert_eq!(custom(&mut w).hex, "#22EE88", "{leave}");
        }
        w.state_mut().execute("edit.undo", json!({})).unwrap();
        assert_eq!(look(&w, inbox).1, FolderIconColor::Account, "{leave}: one Undo");
    }
    let (mut w, _, inbox) = window();
    type_colour(&mut w, "#2E8");
    click(&mut w, "Black or white");
    w.run_steps(4);
    assert_eq!(look(&w, inbox).1, FolderIconColor::Text);
}

/// On a deeply nested row in a narrow pane the icon ends where the name would, before the count.
#[test]
fn the_icon_stays_off_the_count() {
    for end in [200.0, 40.0, 30.0, 26.0, 5.0] {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| crate::nav::row_icon(ui, 0.0, 10.0, end, "inbox", egui::Color32::RED));
        out.textures_delta.clear();
        let drawn: Vec<_> = out.shapes.iter().map(|s| s.clip_rect.intersect(s.shape.visual_bounding_rect())).filter(|r| r.is_positive()).collect();
        assert!(drawn.iter().all(|r| r.max.x <= end), "{end}: {drawn:?}");
        assert_eq!(drawn.is_empty(), end <= 26.0, "{end}");
    }
}

/// The pane's ink for an icon: the account's colour, the name's, the owner's; the name's alone in
/// High Contrast; and quiet text for an account without a colour.
#[test]
fn the_pane_draws_it_in_the_colour_chosen() {
    let (mut w, account, inbox) = window();
    let t = crate::theme::Tokens::get(&w.ctx);
    let ink = |w: &Window, t: &crate::theme::Tokens| {
        let app = w.state();
        crate::nav::folder_ink(app, app.session.mailbox.folder(inbox).unwrap(), t, false)
    };
    w.state_mut().session.mailbox.account_mut(account).unwrap().color = Some(Rgb(10, 20, 30));
    assert_eq!(ink(&w, &t), egui::Color32::from_rgb(10, 20, 30));
    w.state_mut().session.mailbox.account_mut(account).unwrap().color = None;
    assert_eq!(ink(&w, &t), t.text_dim);
    w.state_mut().execute("folder.setIcon", json!({"id": inbox, "color": "text"})).unwrap();
    assert_eq!(ink(&w, &t), t.text);
    w.state_mut().execute("folder.setIcon", json!({"id": inbox, "color": "#FF0000"})).unwrap();
    assert_eq!(ink(&w, &t), egui::Color32::RED);
    assert_eq!(ink(&w, &crate::theme::Tokens { high_contrast: true, ..t }), t.text);
}

/// Every icon has a drawing of its own, not a lettered tile.
#[test]
fn every_icon_is_drawn() {
    for icon in FolderIcon::ALL {
        assert!(crate::icons::NAMES.contains(&crate::nav::icon_drawing(icon)), "{icon:?}");
    }
}

/// An online archive's folder keeps no icon (`folder.setIcon` refuses it): it has no such tab.
#[test]
fn an_online_archives_folder_has_none() {
    let (mut w, account, inbox) = window();
    w.state_mut().dialog = None;
    // (Whose it is doesn't matter here.)
    w.state_mut().session.mailbox.account_mut(account).unwrap().archive_of = Some(account);
    w.state_mut().run("folder.properties", json!({"id": inbox})).unwrap();
    w.run_steps(3);
    assert!(w.query_by_label(Tab::General.label()).is_some());
    assert!(w.query_by_label(Tab::Customization.label()).is_none());
}

/// An account's Properties have no Customization; a folder gone meanwhile is said, not crashed on.
#[test]
fn an_account_has_none_and_a_folder_may_go() {
    let (mut w, account, inbox) = window();
    w.state_mut().session.mailbox.folders.retain(|f| f.id != inbox);
    w.run_steps(3);
    assert!(w.query_by_label("This folder is no longer there.").is_some());
    w.state_mut().dialog = None;
    w.state_mut().run("folder.properties", json!({"account": account})).unwrap();
    w.run_steps(3);
    assert!(w.query_by_label(Tab::General.label()).is_some());
    assert!(w.query_by_label(Tab::Customization.label()).is_none());
}
