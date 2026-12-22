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
    let bold_btn = compose_hit.rect("ribbon", hit_id("format.bold")).expect("format.bold");
    let highlight_btn = compose_hit.rect("ribbon", hit_id("highlight")).expect("highlight");
    assert!(font_box.min.x > font_size.max.x, "font ({font_box:?}) sits right of fontSize ({font_size:?})");
    assert!((font_box.max.x - bold_btn.max.x).abs() < 1.0, "packed rows share right edge: font {font_box:?} vs bold {bold_btn:?}");
    assert!((font_box.max.x - highlight_btn.max.x).abs() < 1.0, "packed rows share right edge: font {font_box:?} vs highlight {highlight_btn:?}");

    // Tabs with an explanatory note (e.g. Help) keep groups at finite x inside the ribbon band.
    h.state_mut().execute("ui.tab", json!({"tab": "Help"})).unwrap();
    h.run_steps(2);
    let help_hit = &h.state().hit;
    let help_band = help_hit.rect("ribbonBand", 0).expect("Help ribbonBand");
    let help_grp = help_hit.rect("ribbonGroup", hit_id("Help")).expect("Help group");
    assert!(
        help_grp.min.x.is_finite() && help_grp.max.x.is_finite() && help_grp.min.x >= help_band.min.x && help_grp.max.x <= help_band.max.x,
        "Help group ({help_grp:?}) stays finite inside band ({help_band:?})"
    );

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

#[test]
fn context_menu_items_place_label_right_of_shortcut_in_hebrew() {
    let _language = RestoreLanguage::hold();
    crate::i18n::set_current(crate::i18n::Lang::Hebrew);
    let label = tl!("Copy").to_owned();
    let shortcut = crate::widgets::key_text("Mod+C");
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut output = None;
    for _ in 0..2 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                crate::rtl::menu_body(ui, |ui| {
                    let _ = crate::text_menu::menu_item(ui, true, "Copy", "Mod+C");
                });
            });
        });
        out.textures_delta.clear();
        output = Some(out);
    }
    let out = output.unwrap();
    let a11y = out.platform_output.accesskit_update.as_ref().expect("accesskit update");
    let expected_a11y = format!("{label} {shortcut}");
    assert!(a11y.nodes.iter().any(|(_, node)| node.label() == Some(expected_a11y.as_str())), "expected accessible button label {expected_a11y:?}");
    let mut label_x = None;
    let mut shortcut_x = None;
    fn collect_text(shape: &egui::epaint::Shape, label: &str, shortcut: &str, lx: &mut Option<f32>, sx: &mut Option<f32>) {
        match shape {
            egui::epaint::Shape::Text(ts) => {
                let text = ts.galley.text();
                if text == label {
                    *lx = Some(ts.pos.x);
                } else if text == shortcut {
                    *sx = Some(ts.pos.x);
                }
            }
            egui::epaint::Shape::Vec(v) => {
                for s in v {
                    collect_text(s, label, shortcut, lx, sx);
                }
            }
            _ => {}
        }
    }
    for cs in &out.shapes {
        collect_text(&cs.shape, &label, &shortcut, &mut label_x, &mut shortcut_x);
    }
    let (lx, sx) = (label_x.expect("painted label"), shortcut_x.expect("painted shortcut"));
    assert!(lx > sx, "RTL menu item label ({lx}) should sit right of shortcut ({sx})");
}

#[test]
fn submenus_place_arrow_left_of_label_and_open_to_the_left_in_hebrew() {
    fn collect_shapes(
        shape: &egui::epaint::Shape,
        parent_label: &str,
        child_label: &str,
        parent_text: &mut Option<Rect>,
        child_text: &mut Option<Rect>,
        arrow_points: &mut Option<Vec<egui::Pos2>>,
    ) {
        match shape {
            egui::epaint::Shape::Text(ts) => {
                let text = ts.galley.text();
                let rect = Rect::from_min_size(ts.pos, ts.galley.size());
                if text == parent_label {
                    *parent_text = Some(rect);
                } else if text == child_label {
                    *child_text = Some(rect);
                }
            }
            egui::epaint::Shape::Path(path) if path.points.len() == 3 => {
                *arrow_points = Some(path.points.clone());
            }
            egui::epaint::Shape::Vec(v) => {
                for s in v {
                    collect_shapes(s, parent_label, child_label, parent_text, child_text, arrow_points);
                }
            }
            _ => {}
        }
    }

    let _language = RestoreLanguage::hold();
    for (lang, expect_rtl) in [(crate::i18n::Lang::Hebrew, true), (crate::i18n::Lang::English, false)] {
        crate::i18n::set_current(lang);
        let ctx = egui::Context::default();
        let parent_label = "תיקייה";
        let child_label = "דואר נכנס";
        let mut parent_btn_rect = Rect::NOTHING;
        let mut click_sent = false;
        let mut last_out = None;

        for pass in 0..5 {
            let mut input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 600.0))), ..Default::default() };
            if pass >= 1 && parent_btn_rect != Rect::NOTHING {
                let pos = parent_btn_rect.center();
                input.events.push(egui::Event::PointerMoved(pos));
                if !click_sent {
                    click_sent = true;
                    input.events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    });
                    input.events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            let mut out = ctx.run_ui(input, |ui| {
                egui::Area::new(egui::Id::unique("rtl_submenu_test_anchor")).fixed_pos(pos2(550.0, 80.0)).show(ui.ctx(), |ui| {
                    let trigger = ui.button("Open Menu");
                    crate::rtl::popup_menu(&trigger).open_memory(Some(egui::SetOpenCommand::Bool(true))).show(|ui| {
                        ui.set_min_width(180.0);
                        let sub = crate::rtl::menu_button(ui, parent_label, |ui| {
                            let _ = ui.button(child_label);
                        });
                        parent_btn_rect = sub.response.rect;
                    });
                });
            });
            out.textures_delta.clear();
            last_out = Some(out);
        }

        let out = last_out.expect("test frame output");
        let mut parent_text = None;
        let mut child_text = None;
        let mut arrow_points = None;
        for cs in &out.shapes {
            collect_shapes(&cs.shape, parent_label, child_label, &mut parent_text, &mut child_text, &mut arrow_points);
        }
        let parent_text = parent_text.expect("parent submenu label painted");
        let child_text = child_text.expect("child submenu label painted");
        let points = arrow_points.expect("submenu triangle arrow painted");
        let arrow_center_x = points.iter().map(|p| p.x).sum::<f32>() / 3.0;

        if expect_rtl {
            assert!(arrow_center_x < parent_text.min.x, "RTL submenu arrow ({arrow_center_x}) should sit left of label ({parent_text:?})");
            let min_pt = points.iter().min_by(|a, b| a.x.total_cmp(&b.x)).expect("triangle vertex");
            let max_pt = points.iter().max_by(|a, b| a.x.total_cmp(&b.x)).expect("triangle vertex");
            let mid_y = points.iter().map(|p| p.y).sum::<f32>() / 3.0;
            assert!((min_pt.y - mid_y).abs() < 1.0 && (max_pt.y - mid_y).abs() > 0.5, "RTL arrow {points:?} should point left");
            assert!(
                child_text.max.x < parent_btn_rect.min.x,
                "RTL submenu item ({child_text:?}) should open left of parent button ({parent_btn_rect:?})"
            );
        } else {
            assert!(arrow_center_x > parent_text.max.x, "LTR submenu arrow ({arrow_center_x}) should sit right of label ({parent_text:?})");
            assert!(
                child_text.min.x > parent_btn_rect.max.x,
                "LTR submenu item ({child_text:?}) should open right of parent button ({parent_btn_rect:?})"
            );
        }
    }
}

#[test]
fn context_menus_right_align_plain_buttons_and_checkmarks_in_hebrew() {
    fn collect_text(shape: &egui::epaint::Shape, target: &str, out: &mut Option<Rect>) {
        match shape {
            egui::epaint::Shape::Text(ts) if ts.galley.text() == target => {
                *out = Some(Rect::from_min_size(ts.pos, ts.galley.size()));
            }
            egui::epaint::Shape::Vec(v) => {
                for s in v {
                    collect_text(s, target, out);
                }
            }
            _ => {}
        }
    }

    let _language = RestoreLanguage::hold();
    crate::i18n::set_current(crate::i18n::Lang::Hebrew);
    let ctx = egui::Context::default();
    let mut output = None;
    for _ in 0..2 {
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.allocate_ui(vec2(220.0, 200.0), |ui| {
                    crate::rtl::menu_body(ui, |ui| {
                        let _ = ui.button("מחק");
                        let _ = ui.add(egui::Button::new((egui::RichText::new("תאריך"), egui::RichText::new("✓"))).min_size(vec2(190.0, 0.0)));
                    });
                });
            });
        });
        out.textures_delta.clear();
        output = Some(out);
    }
    let out = output.expect("menu frame");
    let mut delete_rect = None;
    let mut date_rect = None;
    let mut check_rect = None;
    for cs in &out.shapes {
        collect_text(&cs.shape, "מחק", &mut delete_rect);
        collect_text(&cs.shape, "תאריך", &mut date_rect);
        collect_text(&cs.shape, "✓", &mut check_rect);
    }
    let delete_rect = delete_rect.expect("plain button label");
    let date_rect = date_rect.expect("checked label");
    let check_rect = check_rect.expect("checkmark");
    assert!(delete_rect.max.x > 150.0, "RTL plain menu button ({delete_rect:?}) should hug right edge");
    assert!(check_rect.min.x > date_rect.min.x, "RTL checkmark ({check_rect:?}) should sit right of label ({date_rect:?})");
}

#[test]
fn message_and_folder_context_menus_open_in_hebrew_without_panic() {
    let _language = RestoreLanguage::hold();
    let mut h = window(app("he"), 1200.0);
    let _ = h.state_mut().execute("mail.first", json!({}));
    h.run_steps(2);

    let msg_id = *h.state().session.sel.messages.first().expect("selected message");
    let msg_pos = h.state().hit.rect("message", msg_id).expect("message row").center();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: msg_pos, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE });
        h.step();
    }
    h.run_steps(2);
    assert!(egui::Popup::is_any_open(&h.ctx), "message context menu should open in Hebrew");

    h.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
    h.step();
    h.run_steps(2);
    assert!(!egui::Popup::is_any_open(&h.ctx), "Escape should close message context menu");

    let inbox = h.state().session.view.folder;
    let folder_pos = h.state().hit.rect("folder", inbox).expect("Inbox folder row").center();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: folder_pos, button: egui::PointerButton::Secondary, pressed, modifiers: egui::Modifiers::NONE });
        h.step();
    }
    h.run_steps(2);
    assert!(egui::Popup::is_any_open(&h.ctx), "folder context menu should open in Hebrew");
    let screen = h.ctx.content_rect();
    assert!(screen.is_positive(), "screen rect stays valid: {screen:?}");
}

#[test]
fn rtl_checkbox_places_box_right_of_label_and_toggles_in_hebrew() {
    fn collect_checkbox_geometry(shape: &egui::epaint::Shape, label: &str, text_rect: &mut Option<Rect>, box_rect: &mut Option<Rect>) {
        match shape {
            egui::epaint::Shape::Text(ts) if ts.galley.text() == label => {
                *text_rect = Some(Rect::from_min_size(ts.pos, ts.galley.size()));
            }
            egui::epaint::Shape::Rect(rs)
                if (rs.rect.width() - rs.rect.height()).abs() < 2.0 && rs.rect.width() <= 24.0 && rs.rect.width() >= 10.0 =>
            {
                *box_rect = Some(rs.rect);
            }
            egui::epaint::Shape::Vec(v) => {
                for s in v {
                    collect_checkbox_geometry(s, label, text_rect, box_rect);
                }
            }
            _ => {}
        }
    }

    let _language = RestoreLanguage::hold();
    for (lang, expect_rtl) in [(crate::i18n::Lang::Hebrew, true), (crate::i18n::Lang::English, false)] {
        crate::i18n::set_current(lang);
        let ctx = egui::Context::default();
        let label = if expect_rtl { "חשיבות" } else { "Importance" };
        let mut checked = true;
        let mut changed = false;
        let mut cb_rect = Rect::NOTHING;
        let mut last_out = None;
        for pass in 0..3 {
            let mut input = egui::RawInput::default();
            if pass == 2 {
                let pos = cb_rect.center();
                input.events.push(egui::Event::PointerMoved(pos));
                input.events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                });
                input.events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.allocate_ui(vec2(200.0, 120.0), |ui| {
                        crate::rtl::menu_body(ui, |ui| {
                            let resp = crate::rtl::checkbox(ui, &mut checked, label);
                            cb_rect = resp.rect;
                            if resp.changed() {
                                changed = true;
                            }
                        });
                    });
                });
            });
            out.textures_delta.clear();
            last_out = Some(out);
        }
        assert!(changed && !checked, "clicking checkbox in {lang:?} toggles value and reports changed()");
        let out = last_out.expect("checkbox output");
        let (mut text_rect, mut box_rect) = (None, None);
        for cs in &out.shapes {
            collect_checkbox_geometry(&cs.shape, label, &mut text_rect, &mut box_rect);
        }
        let text_rect = text_rect.expect("checkbox label rect");
        let box_rect = box_rect.expect("checkbox box rect");
        if expect_rtl {
            assert!(box_rect.min.x > text_rect.min.x, "RTL checkbox box ({box_rect:?}) sits right of label ({text_rect:?})");
        } else {
            assert!(box_rect.max.x <= text_rect.min.x + 1.0, "LTR checkbox box ({box_rect:?}) sits left of label ({text_rect:?})");
        }
    }
}

#[test]
fn menu_align_mirrors_position_anchored_popup_in_hebrew() {
    let _language = RestoreLanguage::hold();
    let anchor = pos2(450.0, 200.0);
    for (lang, expect_rtl) in [(crate::i18n::Lang::Hebrew, true), (crate::i18n::Lang::English, false)] {
        crate::i18n::set_current(lang);
        assert_eq!(crate::rtl::menu_align(), if expect_rtl { egui::RectAlign::BOTTOM_END } else { egui::RectAlign::BOTTOM_START });
        let ctx = egui::Context::default();
        let popup_id = egui::Id::unique("calendar_drop_menu_align_test");
        let mut popup_rect = Rect::NOTHING;
        for _ in 0..3 {
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 600.0))), ..Default::default() };
            let mut out = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    if let Some(resp) = egui::Popup::new(popup_id, ui.ctx().clone(), egui::PopupAnchor::Position(anchor), ui.layer_id())
                        .kind(egui::PopupKind::Menu)
                        .align(crate::rtl::menu_align())
                        .layout(crate::rtl::menu_layout())
                        .open(true)
                        .show(|ui| {
                            let _ = ui.allocate_exact_size(vec2(150.0, 26.0), Sense::click());
                        })
                    {
                        popup_rect = resp.response.rect;
                    }
                });
            });
            out.textures_delta.clear();
        }
        assert!(popup_rect.width() >= 150.0, "popup rendered: {popup_rect:?}");
        if expect_rtl {
            assert!(popup_rect.max.x <= anchor.x + 1.0, "RTL position popup ({popup_rect:?}) opens left of anchor ({anchor:?})");
        } else {
            assert!(popup_rect.min.x >= anchor.x - 1.0, "LTR position popup ({popup_rect:?}) opens right of anchor ({anchor:?})");
        }
    }
}

#[test]
fn rtl_submenu_keyboard_navigation_enters_and_returns_with_arrow_right() {
    let _language = RestoreLanguage::hold();
    crate::i18n::set_current(crate::i18n::Lang::Hebrew);

    let ctx = egui::Context::default();
    let mut parent_id = None;
    let mut sibling_id = None;
    let mut child1_id = None;
    let mut child2_id = None;
    let mut child_open = false;

    let run = |events: Vec<egui::Event>,
               parent_id: &mut Option<egui::Id>,
               sibling_id: &mut Option<egui::Id>,
               child1_id: &mut Option<egui::Id>,
               child2_id: &mut Option<egui::Id>,
               child_open: &mut bool| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 600.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            egui::Area::new(egui::Id::unique("rtl_submenu_kb_anchor")).fixed_pos(pos2(550.0, 80.0)).show(ui.ctx(), |ui| {
                let trigger = ui.button("Open");
                crate::rtl::popup_menu(&trigger).open_memory(Some(egui::SetOpenCommand::Bool(true))).show(|ui| {
                    ui.set_min_width(180.0);
                    let sub = crate::rtl::menu_button(ui, "תיקייה", |ui| {
                        *child1_id = Some(ui.button("דואר נכנס").id);
                        *child2_id = Some(ui.button("ארכיון").id);
                    });
                    *parent_id = Some(sub.response.id);
                    *child_open = sub.inner.is_some();
                    *sibling_id = Some(ui.button("הגדרות").id);
                });
            });
        });
        out.textures_delta.clear();
    };

    let key = |k: egui::Key| vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];

    for _ in 0..3 {
        run(Vec::new(), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    }
    let parent = parent_id.expect("parent submenu button id");
    let sibling = sibling_id.expect("sibling menu button id");

    // Focus the submenu button and enter with ArrowLeft -> child opens and focuses first item.
    ctx.memory_mut(|m| m.request_focus(parent));
    run(Vec::new(), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    run(key(egui::Key::ArrowLeft), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    run(Vec::new(), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    let c1 = child1_id.expect("first child item id");
    let c2 = child2_id.expect("second child item id");
    assert!(child_open, "ArrowLeft should open RTL submenu");
    assert_eq!(ctx.memory(|m| m.focused()), Some(c1), "ArrowLeft entry should focus first child item");

    // ArrowDown moves inside child popup, not parent menu.
    run(key(egui::Key::ArrowDown), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    run(Vec::new(), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    assert_eq!(ctx.memory(|m| m.focused()), Some(c2), "ArrowDown should move to second child item");
    assert_ne!(ctx.memory(|m| m.focused()), Some(sibling));

    // ArrowRight inside child returns focus to parent submenu button and closes child.
    run(key(egui::Key::ArrowRight), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    run(Vec::new(), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    assert_eq!(ctx.memory(|m| m.focused()), Some(parent), "ArrowRight should return focus to submenu button");
    assert!(!child_open, "ArrowRight should close RTL submenu");

    // Enter on parent submenu button also opens child and focuses first item.
    run(key(egui::Key::Enter), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    run(Vec::new(), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    assert!(child_open, "Enter should open RTL submenu");
    assert_eq!(ctx.memory(|m| m.focused()), Some(c1), "Enter entry should focus first child item");

    // In a right-to-left submenu Left is the "into" direction: on an ordinary entry it does nothing.
    run(key(egui::Key::ArrowLeft), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    run(Vec::new(), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    assert_eq!(ctx.memory(|m| m.focused()), Some(c1), "ArrowLeft on an ordinary entry keeps focus on it");
    assert!(child_open, "ArrowLeft on an ordinary entry keeps the RTL submenu open");

    // ArrowRight still returns to the parent submenu button and closes the child.
    run(key(egui::Key::ArrowRight), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    run(Vec::new(), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    assert_eq!(ctx.memory(|m| m.focused()), Some(parent), "ArrowRight returns focus to submenu button");
    assert!(!child_open, "ArrowRight return closes RTL submenu");

    // Pointer click opening does not move keyboard focus into the child.
    let parent_rect = ctx.read_response(parent).expect("parent button response").rect;
    let pos = parent_rect.center();
    ctx.memory_mut(|m| m.surrender_focus(parent));
    run(
        vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE },
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE },
        ],
        &mut parent_id,
        &mut sibling_id,
        &mut child1_id,
        &mut child2_id,
        &mut child_open,
    );
    run(Vec::new(), &mut parent_id, &mut sibling_id, &mut child1_id, &mut child2_id, &mut child_open);
    assert!(child_open, "pointer click still opens RTL submenu");
    assert_ne!(ctx.memory(|m| m.focused()), Some(c1), "pointer opening must not move keyboard focus to child item");
}

#[test]
fn rtl_submenu_keeps_arrow_right_inside_focused_text_input() {
    let _language = RestoreLanguage::hold();
    crate::i18n::set_current(crate::i18n::Lang::Hebrew);

    let ctx = egui::Context::default();
    let mut query = String::from("abc");
    let mut parent_id = None;
    let mut input_id = None;
    let mut item_id = None;
    let mut child_open = false;

    let run = |events: Vec<egui::Event>,
               query: &mut String,
               parent_id: &mut Option<egui::Id>,
               input_id: &mut Option<egui::Id>,
               item_id: &mut Option<egui::Id>,
               child_open: &mut bool| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 600.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            egui::Area::new(egui::Id::unique("rtl_submenu_text_anchor")).fixed_pos(pos2(550.0, 80.0)).show(ui.ctx(), |ui| {
                let trigger = ui.button("Open");
                crate::rtl::popup_menu(&trigger).open_memory(Some(egui::SetOpenCommand::Bool(true))).show(|ui| {
                    ui.set_min_width(220.0);
                    let sub = crate::rtl::menu_button(ui, "העברה תמיד", |ui| {
                        let edit = ui.add(egui::TextEdit::singleline(query).desired_width(180.0));
                        *input_id = Some(edit.id);
                        *item_id = Some(ui.button("דואר נכנס").id);
                    });
                    *parent_id = Some(sub.response.id);
                    *child_open = sub.inner.is_some();
                });
            });
        });
        out.textures_delta.clear();
    };

    let key = |k: egui::Key| vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];

    for _ in 0..3 {
        run(Vec::new(), &mut query, &mut parent_id, &mut input_id, &mut item_id, &mut child_open);
    }
    let parent = parent_id.expect("parent submenu button id");

    // Open the RTL submenu via keyboard; first focusable entry is the TextEdit.
    ctx.memory_mut(|m| m.request_focus(parent));
    run(Vec::new(), &mut query, &mut parent_id, &mut input_id, &mut item_id, &mut child_open);
    run(key(egui::Key::ArrowLeft), &mut query, &mut parent_id, &mut input_id, &mut item_id, &mut child_open);
    run(Vec::new(), &mut query, &mut parent_id, &mut input_id, &mut item_id, &mut child_open);
    run(Vec::new(), &mut query, &mut parent_id, &mut input_id, &mut item_id, &mut child_open);
    let edit = input_id.expect("submenu text input id");
    let item = item_id.expect("submenu button id");
    assert!(child_open, "submenu should be open");
    assert_eq!(ctx.memory(|m| m.focused()), Some(edit), "text input should be focused");

    // Place caret at index 1 ("a|bc"), then press ArrowRight: caret moves to index 2 while focus
    // and the open submenu stay intact.
    if let Some(mut state) = egui::text_edit::TextEditState::load(&ctx, edit) {
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(1))));
        state.store(&ctx, edit);
    }
    run(Vec::new(), &mut query, &mut parent_id, &mut input_id, &mut item_id, &mut child_open);
    run(key(egui::Key::ArrowRight), &mut query, &mut parent_id, &mut input_id, &mut item_id, &mut child_open);
    run(Vec::new(), &mut query, &mut parent_id, &mut input_id, &mut item_id, &mut child_open);
    assert!(child_open, "ArrowRight inside focused TextEdit must not close RTL submenu");
    assert_eq!(ctx.memory(|m| m.focused()), Some(edit), "ArrowRight inside focused TextEdit must keep focus in the text input");
    let caret = egui::text_edit::TextEditState::load(&ctx, edit)
        .and_then(|s| s.cursor.char_range())
        .map(|r| r.primary.index)
        .expect("caret after ArrowRight");
    assert_eq!(caret, egui::text::CharIndex(2), "ArrowRight should advance the caret inside the TextEdit");

    // Moving focus to an ordinary menu button restores ArrowRight submenu return.
    ctx.memory_mut(|m| m.request_focus(item));
    run(Vec::new(), &mut query, &mut parent_id, &mut input_id, &mut item_id, &mut child_open);
    run(key(egui::Key::ArrowRight), &mut query, &mut parent_id, &mut input_id, &mut item_id, &mut child_open);
    run(Vec::new(), &mut query, &mut parent_id, &mut input_id, &mut item_id, &mut child_open);
    assert_eq!(ctx.memory(|m| m.focused()), Some(parent), "ArrowRight on ordinary submenu button should still return focus to parent");
    assert!(!child_open, "ArrowRight on ordinary submenu button should close RTL submenu");
}

#[test]
fn rtl_submenu_opens_when_arrowed_onto_and_closes_when_arrowed_past() {
    let _language = RestoreLanguage::hold();
    crate::i18n::set_current(crate::i18n::Lang::Hebrew);

    let ctx = egui::Context::default();
    let mut ids: [Option<egui::Id>; 4] = [None; 4];
    let mut child_open = false;

    // ids: [entry before, submenu button, entry after, first child entry]
    let run = |events: Vec<egui::Event>, ids: &mut [Option<egui::Id>; 4], child_open: &mut bool| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 600.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            egui::Area::new(egui::Id::unique("rtl_submenu_arrow_anchor")).fixed_pos(pos2(550.0, 80.0)).show(ui.ctx(), |ui| {
                let trigger = ui.button("Open");
                crate::rtl::popup_menu(&trigger).open_memory(Some(egui::SetOpenCommand::Bool(true))).show(|ui| {
                    ui.set_min_width(180.0);
                    ids[0] = Some(ui.button("חדש").id);
                    let sub = crate::rtl::menu_button(ui, "תיקייה", |ui| {
                        ids[3] = Some(ui.button("דואר נכנס").id);
                    });
                    ids[1] = Some(sub.response.id);
                    *child_open = sub.inner.is_some();
                    ids[2] = Some(ui.button("הגדרות").id);
                });
            });
        });
        out.textures_delta.clear();
    };
    let key = |k: egui::Key| vec![egui::Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }];

    for _ in 0..3 {
        run(Vec::new(), &mut ids, &mut child_open);
    }
    let [Some(before), Some(parent), Some(after), _] = ids else { panic!("menu entry ids: {ids:?}") };

    ctx.memory_mut(|m| m.request_focus(before));
    run(Vec::new(), &mut ids, &mut child_open);
    assert!(!child_open, "nothing is open before the arrow keys move");

    // ArrowDown onto the submenu button opens its submenu and leaves focus on the button.
    run(key(egui::Key::ArrowDown), &mut ids, &mut child_open);
    run(Vec::new(), &mut ids, &mut child_open);
    run(Vec::new(), &mut ids, &mut child_open);
    assert_eq!(ctx.memory(|m| m.focused()), Some(parent), "ArrowDown should focus the submenu button");
    assert!(child_open, "arrowing onto the submenu button should open it");
    assert_ne!(ctx.memory(|m| m.focused()), ids[3], "opening on focus must not move focus into the submenu");

    // ArrowDown on to the next entry closes it.
    run(key(egui::Key::ArrowDown), &mut ids, &mut child_open);
    run(Vec::new(), &mut ids, &mut child_open);
    run(Vec::new(), &mut ids, &mut child_open);
    assert_eq!(ctx.memory(|m| m.focused()), Some(after), "ArrowDown should move on to the next entry");
    assert!(!child_open, "arrowing past the submenu button should close it");
}

#[test]
fn a_configured_menu_button_inside_a_menu_does_not_open_on_hover_in_english() {
    let _language = RestoreLanguage::hold();
    crate::i18n::set_current(crate::i18n::Lang::English);

    let ctx = egui::Context::default();
    // [Font (configured, #1493), Arrange (plain nested menu)]: (button rect, open)
    let mut state: [(Option<Rect>, bool); 2] = [(None, false); 2];
    let run = |events: Vec<egui::Event>, state: &mut [(Option<Rect>, bool); 2]| {
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(900.0, 600.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            egui::Area::new(egui::Id::unique("ltr_config_menu_anchor")).fixed_pos(pos2(100.0, 80.0)).show(ui.ctx(), |ui| {
                let trigger = ui.button("More");
                crate::rtl::popup_menu(&trigger).open_memory(Some(egui::SetOpenCommand::Bool(true))).show(|ui| {
                    ui.set_min_width(180.0);
                    let config = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
                    let font = crate::rtl::menu_button_config(ui, "Font", config, |ui| {
                        let _ = ui.button("Calibri");
                    });
                    state[0] = (Some(font.response.rect), font.inner.is_some());
                    let arrange = crate::rtl::menu_button(ui, "Arrange", |ui| {
                        let _ = ui.button("By Date");
                    });
                    state[1] = (Some(arrange.response.rect), arrange.inner.is_some());
                });
            });
        });
        out.textures_delta.clear();
    };

    for _ in 0..3 {
        run(Vec::new(), &mut state);
    }
    let (Some(font), Some(arrange)) = (state[0].0, state[1].0) else { panic!("menu buttons: {state:?}") };
    // Font stays a menu button that opens on click, as before #2619 (#1493).
    for _ in 0..3 {
        run(vec![egui::Event::PointerMoved(font.center())], &mut state);
    }
    assert!(!state[0].1, "the configured menu must not open on hover in English");
    // A plain nested menu is a hover submenu, so the hover above would have opened one.
    for _ in 0..3 {
        run(vec![egui::Event::PointerMoved(arrange.center())], &mut state);
    }
    assert!(state[1].1, "a plain nested menu opens on hover");
    assert!(!state[0].1, "Font is still closed");
}

#[test]
fn the_classic_ribbon_first_group_meets_the_band_right_edge_in_hebrew() {
    let _language = RestoreLanguage::hold();
    for width in [1400.0, 1000.0] {
        let mut a = app("he");
        a.execute("ui.ribbonMode", json!({"value": "classic"})).unwrap();
        let mut h = window(a, width);
        for (setup, group) in [(None, "New"), (Some(("mail.reply", "Message")), "Send")] {
            if let Some((command, tab)) = setup {
                let _ = h.state_mut().execute("mail.first", json!({}));
                h.run_steps(2);
                let _ = h.state_mut().execute(command, json!({}));
                h.run_steps(2);
                h.state_mut().execute("ui.tab", json!({"tab": tab})).unwrap();
            }
            h.run_steps(4);
            let hit = &h.state().hit;
            let band = hit.rect("ribbonBand", 0).expect("classic ribbonBand");
            let first = hit.rect("ribbonGroupArea", hit_id(group)).unwrap_or_else(|| panic!("{group} group at {width}"));
            // The commands have the sheet less its 8-point edge on the right in Hebrew.
            let edge = band.max.x - 8.0;
            assert!((first.max.x - edge).abs() <= 1.0, "{group} group ({first:?}) should end at the band's right edge ({edge}) at width {width}");
        }
    }
}
