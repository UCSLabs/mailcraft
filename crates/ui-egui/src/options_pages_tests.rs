// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Options as pages of their own in the card look (General, Mail, Calendar, Accounts,
//! Appearance, Language, Security, Privacy, Advanced), chosen in Options' own column or with
//! `ui.backstage`'s `section`; and all of them, one after another, in the other themes.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use crate::people_view::testing::{self, Window};

fn options(section: &str) -> Window {
    let mut w = testing::modern_window("view.mail");
    let _ = w.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    w.state_mut().execute("ui.backstage", json!({"value": true, "page": "options", "section": section})).unwrap();
    w.run_steps(4);
    w
}

fn click(w: &mut Window, kind: &str, id: u64) {
    let at = w.state().hit.rect(kind, id).unwrap_or_else(|| panic!("no {kind} {id}")).center();
    testing::click(w, at, egui::PointerButton::Primary, 1);
    w.run_steps(3);
}

#[test]
fn a_section_opens_options_on_that_page_and_an_unknown_one_is_refused() {
    let mut w = options("calendar");
    let app = w.state_mut();
    assert_eq!((app.ui.backstage, app.ui.backstage_page.as_str(), app.ui.options_page.as_str()), (true, "options", "calendar"));
    let answer = app.execute("ui.backstage", json!({"value": true, "section": "privacy"})).unwrap();
    assert_eq!((answer["page"].as_str(), answer["section"].as_str()), (Some("options"), Some("privacy")));
    let refused = app.execute("ui.backstage", json!({"value": true, "section": "nowhere"})).unwrap_err();
    assert!(refused.contains("nowhere"), "{refused}");
    assert_eq!(app.ui.options_page, "privacy", "nothing changed");
}

#[test]
fn the_column_lists_the_pages_and_shows_one_at_a_time() {
    let mut w = options("general");
    // Its pages, and the arrow back to File's own column.
    for n in 0..crate::backstage::OPTION_PAGES.len() as u64 {
        assert!(w.state().hit.rect("optionsPage", n).is_some(), "page {n}");
    }
    // General has the tray, not the week numbers; Calendar the other way round.
    assert!(w.query_by_label_contains("Show week numbers").is_none());
    let calendar = crate::backstage::OPTION_PAGES.iter().position(|(code, ..)| *code == "calendar").unwrap() as u64;
    click(&mut w, "optionsPage", calendar);
    assert_eq!(w.state().ui.options_page, "calendar");
    assert!(w.query_by_label_contains("Show week numbers").is_some());
    click(&mut w, "backstageBack", 0);
    assert_eq!((w.state().ui.backstage, w.state().ui.backstage_page.as_str()), (true, "info"), "back to File's column");
}

#[test]
fn appearance_sets_the_theme_the_greys_high_contrast_and_the_reading_pane() {
    let mut w = options("appearance");
    // (Tall enough for every setting of the page to be in view, and so clickable.)
    w.set_size(egui::vec2(1280.0, 1300.0));
    w.run_steps(3);
    // The themes are tiles, the one in use chosen.
    for name in ["Use system setting", "Light", "Classic Light", "Dark", "Modern Light", "Modern Dark"] {
        assert!(w.query_by_role_and_label(Role::RadioButton, name).is_some(), "{name}");
    }
    w.get_by_role_and_label(Role::RadioButton, "Modern Dark").click();
    w.run_steps(3);
    assert_eq!(w.state().ui.theme, crate::theme::Appearance::ModernDark);
    w.get_by_role_and_label(Role::RadioButton, "Blue grey").click();
    w.run_steps(3);
    assert_eq!(w.state().ui.dark_style, crate::theme::DarkStyle::Blue);
    assert!(!w.state().ui.high_contrast);
    w.get_by_role_and_label(Role::CheckBox, "High contrast").click();
    w.run_steps(3);
    assert!(w.state().ui.high_contrast);
    w.get_by_role_and_label(Role::RadioButton, "Bottom").click();
    w.run_steps(3);
    assert_eq!(w.state().session.view.reading_pane, mailcraft_engine::Pane::Bottom);
}

#[test]
fn the_other_themes_have_options_on_one_page() {
    for theme in ["light", "dark", "classicLight"] {
        let mut w = options("general");
        w.state_mut().execute("ui.theme", json!({"value": theme})).unwrap();
        w.set_size(egui::vec2(1280.0, 4000.0));
        w.run_steps(4);
        assert!(w.state().hit.rect("optionsPage", 0).is_none(), "{theme}: no column of pages");
        // General's first, Calendar's last, whichever page was asked for.
        let (first, last) = (w.get_by_label_contains("Animations").rect(), w.get_by_label_contains("Show week numbers").rect());
        assert!(first.max.y < last.min.y, "{theme}: {first:?}, {last:?}");
    }
}

/// In a window too short for all the pages of Options, they scroll under Back: the last of them,
/// Advanced, can still be reached.
#[test]
fn the_pages_scroll_in_a_short_window() {
    let mut w = options("general");
    w.set_size(egui::vec2(1100.0, 400.0));
    w.run_steps(4);
    assert!(w.state().hit.rect("backstageBack", 0).is_some(), "Back is there");
    let general = w.state().hit.rect("optionsPage", 0).expect("General");
    assert!(w.state().hit.rect("optionsPage", 8).is_none(), "Advanced is below the window's foot at first");
    for _ in 0..10 {
        w.hover_at(general.center());
        w.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -120.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
        });
        w.run_steps(2);
    }
    let advanced = w.state().hit.rect("optionsPage", 8).expect("Advanced, scrolled to");
    assert!(advanced.max.y <= 400.0 + 0.5, "{advanced:?}");
    assert!(w.state().hit.rect("backstageBack", 0).is_some(), "Back stays");
}

/// No setting of Options is there twice: two alike on one page (the other themes have all of them on
/// one) share an id, so that a click on one opens both, and egui says so over the window.
#[test]
fn no_setting_is_on_a_page_twice() {
    for theme in ["modernLight", "light", "classicLight"] {
        let mut w = options("general");
        w.state_mut().execute("ui.theme", json!({"value": theme})).unwrap();
        w.set_size(egui::vec2(1280.0, 4000.0));
        let mut clocks = 0;
        for (code, ..) in crate::backstage::OPTION_PAGES {
            w.state_mut().execute("ui.backstage", json!({"value": true, "page": "options", "section": code})).unwrap();
            w.run_steps(3);
            let shapes = &w.output().shapes;
            let texts: Vec<String> =
                shapes.iter().filter_map(|c| if let egui::Shape::Text(t) = &c.shape { Some(t.galley.text().to_string()) } else { None }).collect();
            let clash = texts.iter().find(|t| t.contains("use of widget ID"));
            assert!(clash.is_none(), "{theme} {code}: {clash:?}");
            let here = texts.iter().filter(|t| *t == "Clock").count();
            assert!(here <= 1, "{theme} {code}: {here}");
            clocks += here;
        }
        // (The other themes show every page whichever is asked for.)
        assert_eq!(clocks, if theme == "modernLight" { 1 } else { crate::backstage::OPTION_PAGES.len() }, "{theme}");
    }
}

/// Removing tracking codes is a switch in the card look, in line with the settings beside it, and a
/// check box in the other themes; a click on either turns it over.
#[test]
fn removing_tracking_codes_is_a_switch_beside_the_others() {
    for theme in ["modernLight", "light", "classicLight"] {
        let mut w = options("mail");
        w.state_mut().execute("ui.theme", json!({"value": theme})).unwrap();
        w.set_size(egui::vec2(1280.0, 4000.0));
        w.run_steps(3);
        let tidy = w.state().hit.rect("optionRemoveTrackingCodes", 0).expect("the setting");
        let other = w.state().hit.rect("optionRepliesInWindow", 0).expect("the one before it");
        let (at, was) =
            (if theme == "modernLight" { tidy.max.x - other.max.x } else { tidy.min.x - other.min.x }, w.state().ui.remove_tracking_codes);
        assert!(at.abs() < 0.5, "{theme}: {tidy:?}, {other:?}");
        testing::click(&mut w, tidy.center(), egui::PointerButton::Primary, 1);
        assert_eq!(w.state().ui.remove_tracking_codes, !was, "{theme}");
    }
}

/// The text `text` as drawn: where, and its galley.
fn drawn(w: &Window, text: &str) -> (egui::Rect, std::sync::Arc<egui::Galley>) {
    fn find(shape: &egui::Shape, text: &str) -> Option<(egui::Rect, std::sync::Arc<egui::Galley>)> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == text => Some((t.galley.rect.translate(t.pos.to_vec2()), t.galley.clone())),
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, text)),
            _ => None,
        }
    }
    w.output().shapes.iter().find_map(|c| find(&c.shape, text)).unwrap_or_else(|| panic!("no “{text}”"))
}

fn themes(w: &Window) -> Vec<egui::Rect> {
    (0..crate::theme::Appearance::ALL.len() as u64).map(|n| w.state().hit.rect("optionTheme", n).expect("a theme")).collect()
}

/// Appearance's settings say what they do over the width their control leaves, and the controls
/// end where the row does.
#[test]
fn the_controls_of_appearance_stand_at_the_rows_end() {
    let mut w = options("appearance");
    w.set_size(egui::vec2(1280.0, 1300.0));
    w.run_steps(3);
    let end = themes(&w).last().unwrap().max.x;
    let control = |role, name: &str| w.get_by_role_and_label(role, name).rect();
    for (what, at) in [
        ("greys", w.state().hit.rect("optionDarkStyle", 0).unwrap().max.x),
        ("accent", w.state().hit.rect("optionAccent", crate::theme::Accent::ALL.len() as u64 - 1).unwrap().max.x),
        ("contrast", control(Role::CheckBox, "High contrast").max.x),
        ("reading pane", control(Role::RadioButton, "Off").max.x + 2.0),
        ("writing", control(Role::CheckBox, "Write messages on a light background in the dark theme").max.x),
    ] {
        assert!((at - end).abs() < 1.5, "{what}: {at}, the row's end {end}");
    }
    for said in [
        "Stronger text and edges, in the light or the dark theme.",
        "Messages keep the colours their senders chose, on a white page, while the rest of the window stays dark.",
    ] {
        assert_eq!(drawn(&w, said).1.rows.len(), 1, "{said}");
    }
}

/// The themes stand in one row under what they are where there is room for it, and wrap in a
/// narrower window, inside the page either way and clear of its scroll bar.
#[test]
fn the_themes_stand_in_one_row_and_wrap_in_a_narrow_window() {
    let mut w = options("appearance");
    let tiles = themes(&w);
    let said = drawn(&w, "System follows your computer's light or dark setting.").0;
    assert!(tiles.iter().all(|r| r.min.y == tiles[0].min.y && r.min.y >= said.max.y), "{said:?}, {tiles:?}");
    w.set_size(egui::vec2(820.0, 900.0));
    w.run_steps(4);
    let tiles = themes(&w);
    assert!(tiles[3].min.y >= tiles[0].max.y && tiles[2].min.y == tiles[0].min.y, "three in a line: {tiles:?}");
    let bar = w.output().shapes.iter().find_map(|c| match &c.shape {
        egui::Shape::Rect(r) if (r.rect.width() - 7.0).abs() < 0.1 && r.rect.height() > 100.0 && r.rect.min.x > tiles[0].max.x => Some(r.rect),
        _ => None,
    });
    let bar = bar.expect("the page's scroll bar");
    assert!(tiles.iter().all(|r| r.max.x < bar.min.x), "{bar:?}: {tiles:?}");
    let switch = w.get_by_role_and_label(Role::CheckBox, "High contrast").rect();
    assert!(switch.max.x < bar.min.x, "{bar:?}: {switch:?}");
}

/// A theme's name is whole in every language, with the system's fonts and without them (the letters
/// are of other widths then): no word of it broken, no empty line, and inside its tile.
#[test]
fn the_themes_names_are_whole_in_every_language() {
    let _language = crate::i18n::RestoreLanguage::hold();
    for system_fonts in [true, false] {
        let mut w = options("appearance");
        if !system_fonts {
            crate::theme::install_fonts_with(&w.ctx, &crate::theme::SystemFont::none());
        }
        for lang in mailcraft_i18n::Lang::ALL {
            w.state_mut().execute("ui.language", json!({"language": lang.code()})).unwrap();
            w.run_steps(3);
            for (a, tile) in crate::theme::Appearance::ALL.iter().zip(themes(&w)) {
                let name = crate::i18n::t(a.label());
                let (at, galley) = drawn(&w, name);
                assert!(tile.contains_rect(at), "{} {name}: {at:?} in {tile:?}", lang.code());
                let words = name.split_whitespace().count();
                assert!(!name.contains(' ') || galley.rows.len() <= words, "{} {name}: {} lines", lang.code(), galley.rows.len());
            }
        }
    }
}

/// A theme's tile has its name once, also while the pointer rests on it: no tooltip repeats it.
#[test]
fn a_themes_tile_has_no_tooltip() {
    let mut w = options("appearance");
    let tile = themes(&w)[3];
    w.input_mut().events.push(egui::Event::PointerMoved(tile.center()));
    w.run_steps(90);
    let name = crate::theme::Appearance::ALL[3].label();
    let times = w.output().shapes.iter().filter(|c| matches!(&c.shape, egui::Shape::Text(t) if t.galley.text() == name)).count();
    assert_eq!(times, 1, "{name}");
}

/// The segment under the pointer is filled, with its label in the text's colour.
#[test]
fn a_segment_under_the_pointer_is_filled() {
    for theme in ["modernLight", "modernDark"] {
        let mut w = options("appearance");
        w.set_size(egui::vec2(1280.0, 1300.0));
        w.state_mut().execute("ui.theme", json!({"value": theme})).unwrap();
        w.run_steps(3);
        let segment = w.get_by_role_and_label(Role::RadioButton, "Off").rect();
        w.input_mut().events.push(egui::Event::PointerMoved(segment.center()));
        w.run_steps(3);
        let t = crate::theme::Tokens::get(&w.ctx);
        let on_it = |shape: &egui::Shape| segment.contains(shape.visual_bounding_rect().center());
        let shapes = || w.output().shapes.iter().map(|c| &c.shape).filter(|s| on_it(s));
        assert!(shapes().any(|s| matches!(s, egui::Shape::Rect(r) if r.fill == t.pressed)), "{theme}");
        assert!(shapes().any(|s| matches!(s, egui::Shape::Text(s) if s.galley.text() == "Off" && s.fallback_color == t.text)), "{theme}");
    }
}
