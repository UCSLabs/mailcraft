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
    let cut = h.state().sync_cut_short;
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(super::SYNC_WELL), (true, None::<String>, cut)));
    h.state_mut().session.sync_status = "Done — 10:42".into();
    super::sync_bar_rest(h.state(), &ctx);
    assert!(super::sync_went_well(h.state(), &ctx));
    h.state_mut().session.sync_status = "Sign-in cancelled".into();
    super::sync_bar_rest(h.state(), &ctx);
    assert!(!super::sync_went_well(h.state(), &ctx), "what came after it has no tick");
}

/// What the card look's title row offers to click (Working Offline, Send/Receive problems) is never
/// cut off where the search box leaves the status less room than it needs, and what Send/Receive
/// says keeps room to be read and clicked: the status bar at the window's foot says it all
/// instead. (Its words alone may end in an ellipsis.)
#[test]
fn what_the_title_row_offers_to_click_is_never_cut_off() {
    for offline in [false, true] {
        let mut h = testing::window("view.mail");
        h.state_mut().execute("ui.theme", json!({"value": "light"})).unwrap();
        let added = h.state_mut().execute("account.add", json!({"email": "owner@mail.example", "incoming": {"host": "imap.mail.example"}})).unwrap();
        let id = added["id"].as_u64().unwrap();
        h.state_mut().keep_sync_problems(id, &["Couldn't open \"Projects\": the server said no".to_string()]);
        h.state_mut().session.sync_status = "Done with a problem at 10:42".into();
        if offline {
            h.state_mut().execute("sync.offline", json!({"value": true})).unwrap();
        }
        let (mut in_title, mut at_foot) = (false, false);
        for width in (640..=1280).rev().step_by(20) {
            h.set_size(egui::vec2(width as f32, 700.0));
            h.run_steps(3);
            let t = crate::theme::Tokens::get(&h.ctx);
            let foot = crate::chrome::shows_status_bar(h.state(), &t, &h.ctx);
            (in_title, at_foot) = (in_title || !foot, at_foot || foot);
            let shapes = h.output().shapes.clone();
            let links: &[&str] = if offline { &["Working Offline", "Send/Receive problems"] } else { &["Send/Receive problems"] };
            for label in links {
                let drawn = shapes.iter().find(|c| matches!(&c.shape, egui::Shape::Text(t) if t.galley.text() == *label));
                let drawn = drawn.unwrap_or_else(|| panic!("{width}: {label} is said whole"));
                assert!(drawn.clip_rect.contains_rect(drawn.shape.visual_bounding_rect()), "{width}: {label} is cut off");
            }
            // (In the title row: the status bar at the foot has its own room.)
            let said = h.state().hit.rect("syncStatus", 0).expect("what Send/Receive says");
            assert!(foot || said.width() >= 60.0, "{width}, offline {offline}: what Send/Receive says has {} points", said.width());
        }
        assert!(at_foot, "offline {offline}: the status bar where the title row hasn't the room");
        assert!(offline || in_title, "the title row says it where it has the room");
    }
}

/// A run cut short has no tick, though it found no problem: here its worker goes without a last
/// answer ("Send/Receive stopped unexpectedly"), and so does each run of the round after it.
/// Called off, it is cut short too.
#[test]
fn a_run_cut_short_has_no_tick() {
    use std::sync::{Arc, Mutex, mpsc};
    let mut h = testing::window("view.mail");
    h.state_mut().execute("ui.theme", json!({"value": "light"})).unwrap();
    h.state_mut().execute("account.add", json!({"email": "owner@mail.example", "incoming": {"host": "imap.mail.example"}})).unwrap();
    // A host whose run goes on until it is let go of, then ends without a last answer.
    let sender: Arc<Mutex<Option<mpsc::Sender<mailcraft_model::sync::SyncResult>>>> = Arc::default();
    let kept = sender.clone();
    h.state_mut().services.sync = Some(Box::new(move |_| {
        let (tx, rx) = mpsc::channel();
        if let Ok(mut slot) = kept.lock() {
            *slot = Some(tx);
        }
        rx
    }));
    h.state_mut().execute("ui.sync", json!({"password": "x"})).unwrap();
    h.run_steps(3);
    assert!(h.state().syncing(), "the run is under way");
    // Let go of it, and of each run the round goes on to after it, until none is left.
    for _ in 0..20 {
        drop(sender.lock().unwrap().take());
        h.run_steps(3);
        if !h.state().syncing() {
            break;
        }
    }
    let ctx = h.ctx.clone();
    assert!(!h.state().syncing() && !h.state().has_sync_problems());
    assert_eq!(h.state().session.sync_status, "Send/Receive stopped unexpectedly");
    assert!(!super::sync_went_well(h.state(), &ctx), "no tick beside it");
}

/// The title row measures its tabs as it lays them out, so that it takes the narrow layout
/// (without Undo and Redo) only where it is needed, a message being written's tabs included.
#[test]
fn the_title_tabs_are_measured_by_the_names_they_show() {
    let mut h = testing::window("view.mail");
    h.state_mut().execute("ui.theme", json!({"value": "light"})).unwrap();
    h.state_mut().execute("mail.new", json!({})).unwrap();
    h.set_size(egui::vec2(1400.0, 760.0));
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

/// Search commands (#712) is in the card look's title row, where the row of tabs that has it in
/// Classic Light isn't there; in a narrow window it gives way before the search box does.
#[test]
fn the_title_row_has_search_commands() {
    for theme in ["light", "dark"] {
        let mut h = testing::window("view.mail");
        let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
        h.state_mut().execute("ui.theme", json!({"value": theme})).unwrap();
        h.set_size(egui::vec2(1280.0, 760.0));
        h.run_steps(4);
        let button = h.state().hit.rect("ribbonSearch", 0).expect("Search commands");
        let search = h.state().hit.rect("searchBox", 0).expect("the search box");
        assert!((button.center().y - search.center().y).abs() < 1.0 && button.min.x > search.max.x, "{theme}: {button:?}, the box at {search:?}");
        testing::click(&mut h, button.center(), egui::PointerButton::Primary, 1);
        assert!(testing::dialog(&h) == Some("commands"), "{theme}: it opens Search Commands");
        h.state_mut().dialog = None;
        h.set_size(egui::vec2(700.0, 760.0));
        h.run_steps(4);
        assert!(h.state().hit.rect("ribbonSearch", 0).is_none(), "{theme}: it gives way in a narrow window");
        assert!(h.state().search_box_shown, "{theme}: the search box stays");
    }
}
