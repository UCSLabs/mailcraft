// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The title row is compact (#1158), so the message list and the reading pane keep the height. In
//! the card look the tabs stand in the title row (52 points, a search box of 32) and the ribbon's
//! card is right under it; in Classic Light the row is 36 points with a box of 28, and the tabs
//! and the ribbon start right under it.

use serde_json::json;

use crate::people_view::testing;

#[test]
fn the_title_row_is_compact_and_the_tabs_follow_it() {
    for theme in ["light", "dark", "classicLight"] {
        let mut h = testing::window("view.mail");
        let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
        h.state_mut().execute("ui.theme", json!({"value": theme})).unwrap();
        h.run_steps(4);
        if let Ok(dir) = std::env::var("MAILCRAFT_SHOTS_DIR") {
            h.render().unwrap().save(std::path::Path::new(&dir).join(format!("title-row-{theme}.png"))).unwrap();
        }
        assert!(h.state().search_box_shown, "{theme}: the search box is in the row");
        // The numbers are the ones the row is meant to have, not the constants, so that a row
        // made taller again fails here.
        let search = h.state().hit.rect("searchBox", 0).expect("the search box");
        let new_mail = h.state().hit.rect("ribbon", crate::ribbon::hit_id("mail.new")).expect("New Email in the ribbon");
        if theme == "classicLight" {
            assert!((search.height() - 28.0).abs() < 0.5, "{theme}: the box is 28 points high, {search:?}");
            // Under the row come the tabs (30 points) and then the ribbon's card.
            let below = new_mail.min.y - (search.center().y + 18.0);
            assert!((36.0..46.0).contains(&below), "{theme}: New Email {below} points under the row");
        } else {
            assert!((search.height() - 32.0).abs() < 0.5, "{theme}: the box is 32 points high, {search:?}");
            // The tabs are in the row, beside the box.
            let home = h.state().hit.rect("ribbonTab", crate::ribbon::hit_id("Home")).expect("the Home tab");
            assert!((home.center().y - search.center().y).abs() < 1.0, "{theme}: Home at {home:?}, the box at {search:?}");
            assert!(home.max.x < search.min.x, "{theme}: the tabs before the box");
            // The ribbon's card is right under the row: New Email a little way into it.
            let below = new_mail.min.y - (search.center().y + 26.0);
            assert!((0.0..14.0).contains(&below), "{theme}: New Email {below} points under the row");
        }
    }
}

/// The title row measures its tabs by the names it shows: while a message is being written in the
/// card look, Format Text is "Format" there, and a tab measured by its longer name would take the
/// narrow layout (without Undo and Redo) where it isn't needed.
#[test]
fn the_title_tabs_are_measured_by_the_names_they_show() {
    let mut h = testing::window("view.mail");
    h.state_mut().execute("ui.theme", json!({"value": "light"})).unwrap();
    h.state_mut().execute("mail.new", json!({})).unwrap();
    h.run_steps(4);
    let tabs = crate::ribbon::tabs(h.state());
    assert!(tabs.contains(&"Format Text"), "{tabs:?}");
    // As the row lays them out at this width: each its name and the room either side, a gap after.
    let laid: f32 = tabs.iter().map(|tab| h.state().hit.rect("ribbonTab", crate::ribbon::hit_id(tab)).expect(tab).width()).sum();
    let ctx = h.ctx.clone();
    let mut measured = 0.0;
    ctx.run_ui(egui::RawInput::default(), |ui| measured = crate::ribbon::title_tabs_width(h.state(), ui, crate::ribbon::TITLE_TAB_PAD))
        .drop_without_applying_deltas();
    let expected = laid + tabs.len() as f32 * crate::ribbon::TITLE_TAB_GAP;
    assert!((measured - expected).abs() < 0.5, "measured {measured}, laid out {expected}");
}

/// With the modules at the foot of the pane the title row starts with MailCraft's mark and, where
/// the window is wide enough, its name: the row budgets for both before it keeps the name, Undo
/// and Redo, so that a window made wider never loses the search box a narrower one showed.
#[test]
fn a_wider_window_keeps_the_search_box_with_the_modules_at_the_foot() {
    let mut h = testing::window("view.mail");
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.state_mut().execute("ui.theme", json!({"value": "light"})).unwrap();
    h.state_mut().execute("view.navigationBar", json!({"value": "foot"})).unwrap();
    let mut first_shown = None;
    for width in (640..=1400).step_by(10) {
        h.set_size(egui::vec2(width as f32, 760.0));
        h.run_steps(3);
        assert!(crate::nav::foot_in_use(&h.state().session), "the modules are at the foot");
        let shown = h.state().search_box_shown;
        match first_shown {
            None if shown => first_shown = Some(width),
            Some(from) => assert!(shown, "the search box at {from} points but not at {width}"),
            None => {}
        }
    }
    assert!(first_shown.is_some_and(|w| w <= 900), "the search box from {first_shown:?} points");
}
