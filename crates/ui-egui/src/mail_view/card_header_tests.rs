// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The header above the message list in the card look: the folder's name and its counts, and the
//! buttons of the filters' menu and of the menu of how the list is arranged.

use egui_kittest::kittest::Queryable as _;
use mailcraft_engine::{Filter, Session, SortBy};
use serde_json::json;

use super::*;
use crate::Services;

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

type Window = egui_kittest::Harness<'static, MailApp>;

fn window() -> Window {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let mut harness = egui_kittest::Harness::builder()
        .with_accessibility_check(false)
        .allow_missing_glyphs()
        .with_size(vec2(1280.0, 800.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(
            |ui, app: &mut MailApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    harness.run_steps(4);
    let _ = harness.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    harness.state_mut().execute("ui.theme", json!({"value": "modernLight"})).unwrap();
    harness.run_steps(3);
    harness
}

fn at(h: &Window, kind: &str, id: u64) -> Rect {
    h.state().hit.rect(kind, id).unwrap_or_else(|| panic!("no {kind} {id} on screen"))
}

fn click(h: &mut Window, pos: egui::Pos2) {
    crate::people_view::testing::click(h, pos, egui::PointerButton::Primary, 1);
    h.run_steps(3);
}

fn filter(h: &Window) -> Filter {
    h.state().session.view.filter
}

/// How many dots are painted in `at` in the accent.
fn dots(h: &Window, at: Rect) -> usize {
    let accent = Tokens::get(&h.ctx).accent;
    h.output().shapes.iter().filter(|c| matches!(&c.shape, egui::Shape::Circle(dot) if dot.fill == accent && at.contains(dot.center))).count()
}

#[test]
fn the_filters_are_in_a_menu_whose_button_says_which_is_on() {
    use egui::accesskit::Role;
    let mut h = window();
    let (header, button, sort) = (at(&h, "listHeader", 0), at(&h, "listFilter", 0), at(&h, "listSort", 0));
    assert!(button.max.x < sort.min.x && header.contains_rect(button) && header.contains_rect(sort), "{button:?}, {sort:?}");
    assert!(h.query_by_role_and_label(Role::Button, "Filter").is_some());
    assert_eq!(dots(&h, button), 0);
    click(&mut h, button.center());
    for label in ["✓ All", "✓ Unread", "✓ Flagged", "✓ Has Attachments", "✓ To Me"] {
        assert!(h.query_by_label(label).is_some(), "the menu offers {label}");
    }
    h.get_by_label("✓ Has Attachments").click();
    h.run_steps(4);
    assert_eq!(filter(&h), Filter::Attachments);
    assert!(h.query_by_role_and_label(Role::Button, "Filter · Has Attachments").is_some());
    assert_eq!(dots(&h, button), 1);
    click(&mut h, button.center());
    h.get_by_label("✓ All").click();
    h.run_steps(4);
    assert_eq!((filter(&h), dots(&h, button)), (Filter::All, 0));
}

#[test]
fn the_other_menu_arranges_the_list_and_has_no_filters() {
    let mut h = window();
    let menu = at(&h, "listSort", 0).center();
    click(&mut h, menu);
    for label in ["Subject", "Then By", "Reverse Sort", "Show as Conversations"] {
        assert!(h.query_all_by_label_contains(label).next().is_some(), "the menu offers {label}");
    }
    for label in ["✓ Has Attachments", "✓ To Me"] {
        assert!(h.query_by_label(label).is_none(), "{label} is the other menu's");
    }
    h.get_by_label_contains("Subject").click();
    h.run_steps(4);
    assert_eq!(h.state().session.view.sort, SortBy::Subject);
}

/// The Inbox's name is whole in every language in a list as wide as it is at first.
#[test]
fn the_folders_name_is_whole_in_every_language() {
    fn cut(shape: &egui::Shape, text: &str) -> Option<bool> {
        match shape {
            egui::Shape::Text(t) if t.galley.text() == text => Some(t.galley.elided),
            egui::Shape::Vec(v) => v.iter().find_map(|s| cut(s, text)),
            _ => None,
        }
    }
    let _language = crate::i18n::RestoreLanguage::hold();
    let mut h = window();
    for lang in mailcraft_i18n::Lang::ALL {
        h.state_mut().execute("ui.language", json!({"language": lang.code()})).unwrap();
        h.run_steps(3);
        let name = card_list_title(h.state());
        let header = at(&h, "listHeader", 0);
        let title = h.output().shapes.iter().filter(|c| header.contains(c.shape.visual_bounding_rect().center())).find_map(|c| cut(&c.shape, &name));
        assert_eq!(title, Some(false), "{} {name}", lang.code());
    }
}

#[test]
fn the_counts_say_how_many_are_listed_and_unread() {
    let mut h = window();
    let shown = mailcraft_engine::list::listed(&h.state_mut().session.rows());
    let said = card_list_counts(h.state_mut());
    assert!(said.starts_with(&shown.to_string()) && said.contains("unread"), "{said}");
    assert_eq!(card_list_title(h.state()), "Inbox");
    h.state_mut().execute("view.search", json!({"query": "roadmap"})).unwrap();
    assert_eq!(card_list_title(h.state()), "Results");
    assert!(card_list_counts(h.state_mut()).ends_with("found"));
}

/// Where the text `text` is drawn in the last frame, and in which colour (the first of them).
fn painted(h: &Window, text: &str) -> Option<(Rect, Color32)> {
    fn find(shapes: &[egui::Shape], text: &str) -> Option<(Rect, Color32)> {
        shapes.iter().find_map(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == text => Some((t.galley.rect.translate(t.pos.to_vec2()), t.fallback_color)),
            egui::Shape::Vec(v) => find(v, text),
            _ => None,
        })
    }
    let shapes: Vec<egui::Shape> = h.output().shapes.iter().map(|c| c.shape.clone()).collect();
    find(&shapes, text)
}

/// A row in the card look, as the design has it: the time on the sender's line (the other themes
/// keep it on the subject's), and an unread sender in the text's colour, not the accent's.
#[test]
fn a_rows_time_is_on_the_senders_line_and_an_unread_sender_in_the_texts_colour() {
    for theme in ["light", "classicLight"] {
        let mut h = window();
        h.state_mut().execute("ui.theme", json!({"value": theme})).unwrap();
        h.run_steps(4);
        let t = Tokens::get(&h.ctx);
        let ids: Vec<u64> = h.state_mut().session.rows().iter().map(|r| r.id).collect();
        let s = &h.state().session;
        let m = ids.iter().filter_map(|id| s.mailbox.message(*id)).find(|m| !m.read && !m.pinned).cloned().expect("an unread message");
        let date = crate::dates::list_label(mailcraft_engine::list::when(&m), s.now(), s.offset_at(m.date), s.prefs.twelve_hour);
        let (time, _) = painted(&h, &date).expect("its time");
        let (sender, ink) = painted(&h, m.from.display()).expect("its sender");
        let same_line = (time.center().y - sender.center().y).abs() < 3.0;
        assert_eq!(same_line, t.cards, "{theme}: time {time:?}, sender {sender:?}");
        if t.cards {
            assert_eq!(ink, t.text, "{theme}: an unread sender in the text's colour");
        } else {
            assert_ne!(ink, t.text, "{theme}: an unread sender in the accent's");
        }
    }
}

/// The texts drawn in the last frame that have a part on `fill`.
pub(super) fn marked(h: &egui_kittest::Harness<'static, MailApp>, fill: Color32) -> Vec<String> {
    fn find(shapes: &[egui::Shape], fill: Color32, out: &mut Vec<String>) {
        for s in shapes {
            match s {
                egui::Shape::Text(t) if t.galley.job.sections.iter().any(|s| s.format.background == fill) => out.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => find(v, fill, out),
                _ => {}
            }
        }
    }
    let shapes: Vec<egui::Shape> = h.output().shapes.iter().map(|c| c.shape.clone()).collect();
    let mut out = Vec::new();
    find(&shapes, fill, &mut out);
    out
}

/// What a search found is marked (#2086) in the subjects and previews of the list and, in the card
/// look, in the reading pane's subject too, on its stronger yellow.
#[test]
fn what_a_search_found_is_marked_in_the_card_look() {
    let mut h = window();
    h.state_mut().execute("view.search", json!({"query": "atlas"})).unwrap();
    h.state_mut().execute("mail.first", json!({})).unwrap();
    h.run_steps(4);
    let t = Tokens::get(&h.ctx);
    let found = marked(&h, t.find_highlight);
    assert!(found.iter().any(|s| s == "Welcome to the Atlas project"), "{found:?}");
    assert!(found.iter().filter(|s| s.as_str() == "Welcome to the Atlas project").count() >= 2, "the list's and the reading pane's: {found:?}");
    h.state_mut().execute("ui.theme", json!({"value": "classicLight"})).unwrap();
    h.run_steps(4);
    let t = Tokens::get(&h.ctx);
    let found = marked(&h, t.find_highlight);
    assert_eq!(found.iter().filter(|s| s.as_str() == "Welcome to the Atlas project").count(), 1, "the list's alone: {found:?}");
}

/// In columns, whose rows are drawn without the lines of the list's other looks, the subject's
/// match is marked too, after a mark in front of a draft's ("[Draft]").
#[test]
fn what_a_search_found_is_marked_in_columns() {
    let mut h = window();
    h.state_mut().execute("view.readingPane", json!({"value": "off"})).unwrap();
    h.state_mut().execute("view.columns", json!({"enabled": true})).unwrap();
    h.state_mut().execute("view.search", json!({"query": "subject:atlas"})).unwrap();
    h.run_steps(4);
    let t = Tokens::get(&h.ctx);
    let id = h.state_mut().session.rows().first().map(|r| r.id).expect("a message found");
    assert!(
        h.state().hit.rect("messageColumn", id.saturating_mul(16).saturating_add(mailcraft_engine::columns::Column::Subject as u64)).is_some(),
        "in columns"
    );
    let found = marked(&h, t.find_highlight);
    assert!(found.iter().any(|s| s.starts_with("Welcome to the Atlas project")), "{found:?}");
    h.state_mut().execute("ui.theme", json!({"value": "classicLight"})).unwrap();
    h.run_steps(4);
    let t = Tokens::get(&h.ctx);
    assert!(marked(&h, t.find_highlight).iter().any(|s| s.starts_with("Welcome to the Atlas project")), "the other themes' too");
}
