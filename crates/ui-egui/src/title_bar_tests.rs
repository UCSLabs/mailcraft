// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The title row is compact (#1158): the search box, the account's picture and the buttons fit a
//! row of 36 points, and the tabs and the ribbon start right under it, so the message list and
//! the reading pane keep the height.

use serde_json::json;

use crate::people_view::testing;

#[test]
fn the_title_row_is_compact_and_the_tabs_follow_it() {
    for theme in ["light", "dark"] {
        let mut h = testing::window("view.mail");
        let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
        h.state_mut().execute("ui.theme", json!({"value": theme})).unwrap();
        h.run_steps(4);
        if let Ok(dir) = std::env::var("MAILCRAFT_SHOTS_DIR") {
            h.render().unwrap().save(std::path::Path::new(&dir).join(format!("title-row-{theme}.png"))).unwrap();
        }
        assert!(h.state().search_box_shown, "the search box is in the row");
        // The numbers are the ones the row is meant to have (36 points, a box of 28), not the
        // constants, so that a row made taller again fails here.
        let search = h.state().hit.rect("searchBox", 0).expect("the search box");
        assert!((search.height() - 28.0).abs() < 0.5, "{theme}: the box is 28 points high, {search:?}");
        let row_bottom = search.center().y + 18.0;
        // Under the row come the tabs (30 points) and then the ribbon's card, 13 points further
        // down: 43 in all. A taller row (48 points, as before) would put New Email 49 down.
        let new_mail = h.state().hit.rect("ribbon", crate::ribbon::hit_id("mail.new")).expect("New Email in the ribbon");
        let below = new_mail.min.y - row_bottom;
        assert!((40.0..46.0).contains(&below), "{theme}: New Email {below} points under the row");
    }
}

/// View › Ribbon Layout › Clean Header (`ui.cleanHeader`): the title bar without the two pills,
/// the row of tabs without Search commands and the search box's hint without its examples; and
/// all of them back when it is turned off again. Help keeps Report a Problem and Search Commands.
#[test]
fn clean_header_hides_the_helpers_and_brings_them_back() {
    use egui_kittest::kittest::Queryable as _;
    let mut h = testing::window("view.mail");
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.run_steps(4);
    let shown = |h: &egui_kittest::Harness<'_, crate::MailApp>| {
        [
            h.query_by_label("Report a Problem").is_some(),
            h.query_by_label("Copy Diagnostics").is_some(),
            h.state().hit.rect("ribbonSearch", 0).is_some(),
        ]
    };
    assert!(!h.state().ui.clean_header, "off until the owner turns it on");
    assert_eq!(shown(&h), [true; 3]);
    assert_eq!(crate::chrome::search_hint(h.state()), "Search mail (try from:, has:attachment, is:unread)");

    assert_eq!(h.state_mut().execute("ui.cleanHeader", json!({"value": true})).unwrap(), json!({"value": true}));
    h.run_steps(4);
    assert_eq!(shown(&h), [false; 3]);
    assert_eq!(crate::chrome::search_hint(h.state()), "Search mail");
    // The search box itself stays.
    assert!(h.state().search_box_shown);
    // Kept with the other window settings.
    assert_eq!(serde_json::to_value(&h.state().ui).unwrap()["cleanHeader"], json!(true));
    // Help still has both.
    assert!(h.state().enabled("ui.reportProblem") && h.state().enabled("ui.copyDiagnostics"));

    // Without `value` it turns over.
    assert_eq!(h.state_mut().execute("ui.cleanHeader", json!({})).unwrap(), json!({"value": false}));
    h.run_steps(4);
    assert_eq!(shown(&h), [true; 3]);
    assert!(h.state_mut().execute("ui.cleanHeader", json!({"value": "yes"})).is_err());
}

/// The switch is in the Ribbon Layout menu, under the two layouts, checked while it is on.
#[test]
fn clean_header_is_in_the_ribbon_layout_menu() {
    use egui_kittest::kittest::Queryable as _;
    let mut h = testing::window("view.mail");
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.state_mut().execute("ui.tab", json!({"tab": "View"})).unwrap();
    h.run_steps(4);
    // (Both the View tab and the ribbon's right end have a Ribbon Layout menu.)
    h.get_all_by_label("Ribbon Layout").next().expect("Ribbon Layout").click();
    h.run_steps(4);
    h.get_by_label_contains("Clean Header").click();
    h.run_steps(4);
    assert!(h.state().ui.clean_header);
    assert!(h.query_by_label("Report a Problem").is_none());
}
