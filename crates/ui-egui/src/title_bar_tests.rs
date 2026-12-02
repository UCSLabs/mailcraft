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

/// macOS' integrated title bar keeps its own row in the light and dark themes, which then has no
/// room for what the status bar says: the status bar stays at the window's foot. Classic Light
/// always has it; the card look's own title bar says what it would.
#[test]
fn the_integrated_title_bar_keeps_the_status_bar() {
    for (theme, integrated, shown) in [("light", false, false), ("light", true, true), ("dark", true, true), ("classicLight", false, true)] {
        let mut h = testing::window("view.mail");
        h.state_mut().execute("ui.theme", json!({"value": theme})).unwrap();
        h.state_mut().integrated_titlebar = integrated;
        h.state_mut().execute("sync.offline", json!({"value": true})).unwrap();
        h.run_steps(2);
        let t = crate::theme::Tokens::get(&h.ctx);
        assert_eq!(crate::chrome::shows_status_bar(h.state(), &t, &h.ctx), shown, "{theme}, integrated title bar {integrated}");
        let offline = h.state().hit.rect("workingOffline", 0).expect("Working Offline remains visible");
        assert_eq!(offline.center().y > h.ctx.content_rect().center().y, shown);
    }
}

/// A card-look title row too narrow for what the status bar would say: the status bar comes back
/// at the window's foot, so that nothing it offers (Cancel, Working Offline) is out of reach.
#[test]
fn a_title_row_too_narrow_for_the_status_brings_the_status_bar_back() {
    let mut h = testing::window("view.mail");
    h.state_mut().execute("ui.theme", json!({"value": "light"})).unwrap();
    h.run_steps(3);
    let t = crate::theme::Tokens::get(&h.ctx);
    assert!(!crate::chrome::shows_status_bar(h.state(), &t, &h.ctx), "wide: the title row says it");
    h.set_size(egui::vec2(640.0, 700.0));
    h.run_steps(4);
    assert!(crate::chrome::shows_status_bar(h.state(), &t, &h.ctx), "narrow: the status bar says it");
}

/// The tick before what Send/Receive says is for a run that finished without a problem, and only
/// while that is what it says: not for words that came after it (a cancelled sign-in).
#[test]
fn the_tick_is_for_a_run_that_went_well() {
    let mut h = testing::window("view.mail");
    h.run_steps(2);
    let ctx = h.ctx.clone();
    h.state_mut().session.sync_status = "Sign-in cancelled".into();
    super::sync_bar_rest(h.state(), &ctx);
    assert!(!super::sync_went_well(h.state(), &ctx), "no run finished");
    // A run was going on, and has finished without a problem.
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(super::SYNC_WELL), (true, None::<String>)));
    h.state_mut().session.sync_status = "Done — 10:42".into();
    super::sync_bar_rest(h.state(), &ctx);
    assert!(super::sync_went_well(h.state(), &ctx));
    h.state_mut().session.sync_status = "Sign-in cancelled".into();
    super::sync_bar_rest(h.state(), &ctx);
    assert!(!super::sync_went_well(h.state(), &ctx), "what came after it has no tick");
}
