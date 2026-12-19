// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The header above the message list in the card look: the folder's name and its counts, All,
//! Unread and a third filter as a segmented control, and the menu of how the list is arranged.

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

#[test]
fn the_header_names_the_folder_and_its_filters_are_a_segmented_control() {
    let mut h = window();
    assert!(crate::theme::Tokens::get(&h.ctx).cards, "the light theme is the card look");
    let header = at(&h, "listHeader", 0);
    // All, Unread and Flagged, side by side, between the folder's name and the menu.
    let (all, unread, flagged, menu) = (at(&h, "listTab", 0), at(&h, "listTab", 1), at(&h, "listTab", 2), at(&h, "listSort", 0));
    assert!(header.min.x + 100.0 < all.min.x && all.max.x <= unread.min.x && unread.max.x <= flagged.min.x && flagged.max.x < menu.min.x);
    assert!(menu.max.x <= header.max.x && header.contains(all.center()) && header.contains(menu.center()));
    assert!(h.query_by_label("Flagged").is_some());
    click(&mut h, unread.center());
    assert_eq!(filter(&h), Filter::Unread);
    click(&mut h, flagged.center());
    assert_eq!(filter(&h), Filter::Flagged);
    click(&mut h, all.center());
    assert_eq!(filter(&h), Filter::All);
    // A filter that has no place of its own is the third while it is in use.
    h.state_mut().execute("view.filter", json!({"value": "attachments"})).unwrap();
    h.run_steps(3);
    let segment = |h: &Window, label: &str| h.query_by_role_and_label(egui::accesskit::Role::RadioButton, label).is_some();
    assert!(segment(&h, "Has Attachments") && !segment(&h, "Flagged"));
}

#[test]
fn the_menu_arranges_and_filters_the_list() {
    let mut h = window();
    let menu = at(&h, "listSort", 0).center();
    click(&mut h, menu);
    for label in ["Subject", "Reverse Sort", "Show as Conversations", "Has Attachments", "To Me"] {
        assert!(h.query_all_by_label_contains(label).next().is_some(), "the menu offers {label}");
    }
    h.get_by_label_contains("Subject").click();
    h.run_steps(4);
    assert_eq!(h.state().session.view.sort, SortBy::Subject);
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

/// A row in the card look, as the design has it: the time on the sender's line (Classic Light
/// keeps it on the subject's), and an unread sender in the text's colour, not the accent's.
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

/// What a search found is marked (#2086) in the subjects and previews of the list and, from the card
/// look on, in the reading pane's subject too; in the card look on its stronger yellow, and in
/// Classic Light as well.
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
    assert!(found.iter().filter(|s| s.as_str() == "Welcome to the Atlas project").count() >= 2, "Classic Light's too: {found:?}");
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
    assert!(marked(&h, t.find_highlight).iter().any(|s| s.starts_with("Welcome to the Atlas project")), "Classic Light's too");
}
