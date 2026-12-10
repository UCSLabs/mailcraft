// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Right-to-left ribbon and popup menu geometry tests (#2619).

use mailcraft_engine::Session;

use super::*;
use crate::Services;
use crate::i18n::RestoreLanguage;

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

type Window = egui_kittest::Harness<'static, MailApp>;

fn app(language: &str) -> MailApp {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.execute("ui.language", json!({"language": language})).unwrap();
    app
}

fn window(app: MailApp, width: f32) -> Window {
    let mut harness =
        egui_kittest::Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(vec2(width, 700.0)).build_ui_state(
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

fn click(harness: &mut Window, pos: egui::Pos2) {
    harness.event(egui::Event::PointerMoved(pos));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        harness.step();
    }
    harness.run_steps(3);
}

#[test]
fn the_tab_strip_and_simplified_ribbon_mirror_in_hebrew() {
    let _language = RestoreLanguage::hold();
    let h = window(app("he"), 1200.0);
    let hit = &h.state().hit;

    let file = hit.rect("ribbonTab", hit_id("File")).expect("File tab");
    let home = hit.rect("ribbonTab", hit_id("Home")).expect("Home tab");
    let send = hit.rect("ribbonTab", hit_id("Send / Receive")).expect("Send / Receive tab");
    let help = hit.rect("ribbonTab", hit_id("Help")).expect("Help tab");
    let search = hit.rect("ribbonSearch", 0).expect("Search commands button");
    assert!(file.min.x > home.min.x, "File ({file:?}) starts right of Home ({home:?}) in RTL");
    assert!(home.min.x > send.min.x, "Home ({home:?}) sits right of Send / Receive ({send:?})");
    assert!(send.min.x > help.min.x, "Send / Receive ({send:?}) sits right of Help ({help:?})");
    assert!(search.max.x <= help.min.x, "Search ({search:?}) sits at trailing left edge before Help ({help:?})");

    let new_mail = hit.rect("ribbon", hit_id("mail.new")).expect("mail.new button");
    let move_btn = hit.rect("ribbon", hit_id("moveMessages")).expect("moveMessages button");
    let band = hit.rect("ribbonBand", 0).expect("ribbonBand");
    let mode = hit.rect("ribbonMode", 0).expect("ribbonMode");
    assert!(new_mail.min.x > move_btn.max.x, "first button ({new_mail:?}) sits right of Move ({move_btn:?})");
    assert!(mode.center().x < band.center().x, "Ribbon Layout ({mode:?}) sits at left end of band ({band:?})");

    // Narrow simplified ribbon places `…` at the left end of the band.
    let narrow = window(app("he"), 480.0);
    let narrow_hit = &narrow.state().hit;
    let more = narrow_hit.rect("ribbonMore", 0).expect("narrow simplified ribbonMore");
    let narrow_new = narrow_hit.rect("ribbon", hit_id("mail.new")).expect("narrow mail.new");
    assert!(more.max.x < narrow_new.min.x, "overflow button ({more:?}) sits left of shown buttons ({narrow_new:?})");

    // English stays left-to-right.
    let en = window(app("en"), 1200.0);
    let en_hit = &en.state().hit;
    let en_file = en_hit.rect("ribbonTab", hit_id("File")).expect("LTR File tab");
    let en_home = en_hit.rect("ribbonTab", hit_id("Home")).expect("LTR Home tab");
    let en_help = en_hit.rect("ribbonTab", hit_id("Help")).expect("LTR Help tab");
    let en_search = en_hit.rect("ribbonSearch", 0).expect("LTR Search commands button");
    let en_band = en_hit.rect("ribbonBand", 0).expect("LTR ribbonBand");
    let en_mode = en_hit.rect("ribbonMode", 0).expect("LTR ribbonMode");
    assert!(en_file.max.x <= en_home.min.x && en_home.min.x < en_help.min.x);
    assert!(en_search.min.x >= en_help.max.x);
    assert!(en_mode.center().x > en_band.center().x);
}

#[test]
fn the_classic_ribbon_groups_and_pickers_mirror_in_hebrew() {
    let _language = RestoreLanguage::hold();
    let mut a = app("he");
    a.execute("ui.ribbonMode", json!({"value": "classic"})).unwrap();
    let mut h = window(a, 1400.0);
    let hit = &h.state().hit;

    let new_grp = hit.rect("ribbonGroup", hit_id("New")).expect("New group");
    let delete_grp = hit.rect("ribbonGroup", hit_id("Delete")).expect("Delete group");
    let move_grp = hit.rect("ribbonGroup", hit_id("Move")).expect("Move group");
    let band = hit.rect("ribbonBand", 0).expect("classic ribbonBand");
    let mode = hit.rect("ribbonMode", 0).expect("classic ribbonMode");
    assert!(new_grp.min.x > delete_grp.max.x, "New ({new_grp:?}) sits right of Delete ({delete_grp:?})");
    assert!(delete_grp.min.x > move_grp.max.x, "Delete ({delete_grp:?}) sits right of Move ({move_grp:?})");
    assert!(mode.center().x < band.center().x, "classic Ribbon Layout ({mode:?}) sits on left edge of band ({band:?})");

    // Inside a group, leading cells sit right of trailing cells.
    let new_mail = hit.rect("ribbon", hit_id("mail.new")).expect("classic mail.new");
    let new_items = hit.rect("ribbon", hit_id("newItems")).expect("classic newItems");
    assert!(new_mail.min.x > new_items.max.x, "newMail ({new_mail:?}) sits right of newItems ({new_items:?})");

    // All tabs render cleanly in RTL classic mode, including message formatting pickers and packed rows.
    for cmd in [
        ("view.calendar", json!({})),
        ("view.people", json!({})),
        ("view.tasks", json!({})),
        ("view.mail", json!({})),
        ("mail.first", json!({})),
        ("mail.reply", json!({})),
    ] {
        let _ = h.state_mut().execute(cmd.0, cmd.1);
        h.run_steps(2);
    }
    let compose_hit = &h.state().hit;
    let font_box = compose_hit.rect("ribbon", hit_id("font")).expect("font picker");
    let font_size = compose_hit.rect("ribbon", hit_id("fontSize")).expect("fontSize picker");
    assert!(font_box.min.x > font_size.max.x, "font ({font_box:?}) sits right of fontSize ({font_size:?})");

    // Narrow classic ribbon places `…` left of shown groups.
    let mut narrow_app = app("he");
    narrow_app.execute("ui.ribbonMode", json!({"value": "classic"})).unwrap();
    let narrow = window(narrow_app, 480.0);
    let narrow_hit = &narrow.state().hit;
    let more = narrow_hit.rect("ribbonMore", 0).expect("narrow classic ribbonMore");
    let narrow_new_grp = narrow_hit.rect("ribbonGroup", hit_id("New")).expect("narrow New group");
    assert!(more.max.x < narrow_new_grp.min.x, "classic overflow ({more:?}) sits left of shown New ({narrow_new_grp:?})");

    // English classic keeps leading groups on the left.
    let mut en_app = app("en");
    en_app.execute("ui.ribbonMode", json!({"value": "classic"})).unwrap();
    let en = window(en_app, 1400.0);
    let en_hit = &en.state().hit;
    assert!(en_hit.rect("ribbonGroup", hit_id("New")).unwrap().max.x < en_hit.rect("ribbonGroup", hit_id("Delete")).unwrap().min.x);
}

#[test]
fn popup_menus_open_within_the_window_in_hebrew() {
    let _language = RestoreLanguage::hold();
    let mut h = window(app("he"), 1200.0);
    let mode_btn = h.state().hit.rect("ribbonMode", 0).expect("ribbonMode button").center();
    click(&mut h, mode_btn);
    assert!(egui::Popup::is_any_open(&h.ctx), "Ribbon Layout popup should open in Hebrew");

    let mut classic = app("he");
    classic.execute("ui.ribbonMode", json!({"value": "classic"})).unwrap();
    let mut hc = window(classic, 1200.0);
    let rules_btn = hc.state().hit.rect("ribbon", hit_id("rules")).expect("rules button").center();
    click(&mut hc, rules_btn);
    let popup = hc.state().hit.rect("ribbonPopup", 0).expect("Rules popup bounds");
    let screen = hc.ctx.content_rect();
    assert!(popup.min.x >= screen.min.x - 1.0 && popup.max.x <= screen.max.x + 1.0, "popup {popup:?} stays within {screen:?}");
}
