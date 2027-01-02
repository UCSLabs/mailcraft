// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Exit item at the foot of the File column (#3375): it quits MailCraft the way the tray
//! icon's Quit does — the app's own quit, never a hide to the system tray — and stands at the
//! foot of the column on every page. The browser build has no app to quit, so it has no Exit.

use mailcraft_engine::Session;
use serde_json::json;

use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC, as the tests' clock.
const NOW: i64 = 1_791_993_600;

fn app() -> MailApp {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app
}

/// The whole window in a harness that is kept, for tests that click and look at the result.
fn window(app: MailApp) -> egui_kittest::Harness<'static, MailApp> {
    let mut harness =
        egui_kittest::Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
            |ui, app: &mut MailApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    harness.run_steps(3);
    harness
}

fn click_at(harness: &mut egui_kittest::Harness<'static, MailApp>, pos: egui::Pos2) {
    harness.event(egui::Event::PointerMoved(pos));
    harness.step();
    for pressed in [true, false] {
        harness.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        harness.step();
    }
    harness.run_steps(2);
}

/// Where the Exit item stands, as the window records it.
fn exit_rect(harness: &egui_kittest::Harness<'static, MailApp>) -> Option<egui::Rect> {
    harness.state().hit.rect("filePage_exit", 0)
}

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use super::*;

    /// The File column ends with an Exit item at its foot, below the pages, and clicking it
    /// asks the app to quit — the close button's hide to the system tray is the host's to
    /// decide, and an explicit quit never takes that road.
    #[test]
    fn the_file_column_ends_with_an_exit_item_that_quits() {
        let mut harness = window(app());
        harness.state_mut().execute("ui.backstage", json!({"value": true})).unwrap();
        harness.run_steps(2);
        let rect = exit_rect(&harness).expect("the File column has an Exit item");
        // At the foot of the column down the window's left, above the status bar.
        assert!(rect.max.y > 740.0, "Exit stands at the foot of the column, at {rect:?}");
        assert!(rect.max.x <= 320.0, "Exit stands in the column at the window's left, at {rect:?}");
        click_at(&mut harness, rect.center());
        assert!(harness.state().quit_requested, "Exit quits MailCraft");
    }

    /// The keyboard shows where it is: Tab, over the pages, comes to Exit, which has a
    /// ring around it only then, and Enter quits.
    #[test]
    fn exit_shows_that_the_keyboard_is_on_it() {
        let mut harness = window(app());
        harness.state_mut().execute("ui.backstage", json!({"value": true})).unwrap();
        harness.run_steps(2);
        let row = exit_rect(&harness).expect("the File column has an Exit item");
        let ring = crate::theme::Tokens::get(&harness.ctx).focus_ring;
        let ringed = |harness: &egui_kittest::Harness<'static, MailApp>| {
            harness.output().shapes.iter().any(|s| matches!(&s.shape, egui::Shape::Rect(r) if r.stroke.color == ring && row.contains_rect(r.rect)))
        };
        assert!(!ringed(&harness), "no ring without the keyboard");
        for _ in 0..80 {
            if ringed(&harness) {
                break;
            }
            harness.key_press(egui::Key::Tab);
            harness.run_steps(2);
        }
        assert!(ringed(&harness), "Tab comes to Exit, and it shows");
        harness.key_press(egui::Key::Enter);
        harness.run_steps(2);
        assert!(harness.state().quit_requested, "Enter quits");
    }

    /// The Exit item stands at the foot of the column on every page, and quitting works from the
    /// Options page too — where the "Close to system tray" switch is, the page the issue was
    /// raised on (#3375).
    #[test]
    fn exit_stands_at_the_foot_of_the_column_on_every_page() {
        for page in ["info", "open", "options", "signatures", "about"] {
            let mut harness = window(app());
            harness.state_mut().execute("ui.backstage", json!({"value": true, "page": page})).unwrap();
            harness.run_steps(2);
            let rect = exit_rect(&harness).unwrap_or_else(|| panic!("the File column has an Exit item on the {page} page"));
            assert!(rect.max.y > 740.0, "{page}: Exit stands at the foot of the column, at {rect:?}");
            if page == "options" {
                harness.state_mut().ui.close_to_tray = true;
                harness.run_steps(1);
                let rect = exit_rect(&harness).expect("the Exit item is still there");
                click_at(&mut harness, rect.center());
                assert!(harness.state().quit_requested, "Exit quits even with Close to system tray on");
            }
        }
    }

    fn smallest(percent: u32) -> egui_kittest::Harness<'static, MailApp> {
        let mut harness = egui_kittest::Harness::builder()
            .with_accessibility_check(false)
            .allow_missing_glyphs()
            .with_size(egui::vec2(760.0, 480.0))
            .build_ui_state(
                |ui, app: &mut MailApp| {
                    let ctx = ui.ctx().clone();
                    app.logic(&ctx);
                    app.ui(ui);
                },
                app(),
            );
        harness.state_mut().execute("ui.interfaceSize", json!({"value": percent})).unwrap();
        harness.run_steps(3);
        harness.state_mut().execute("ui.dismissReminder", json!({"all": true})).unwrap();
        harness.state_mut().execute("ui.backstage", json!({"value": true, "page": "info"})).unwrap();
        harness.run_steps(2);
        harness
    }

    fn page_row(harness: &egui_kittest::Harness<'static, MailApp>, code: &str) -> Option<egui::Rect> {
        harness.state().hit.rect(&format!("filePage_{code}"), 0)
    }

    /// In the smallest window at a large interface size the pages scroll above Exit: a row is
    /// recorded with only the part in sight, or not at all, so none reaches Exit; each can be
    /// scrolled into view and opens its page; and the top of Exit is its own (#3375).
    #[test]
    fn the_pages_scroll_above_exit_in_a_short_column() {
        let codes = ["general", "appearance", "accounts", "security", "info", "open", "signatures", "about"];
        for percent in [175, 200] {
            let mut harness = smallest(percent);
            let exit = exit_rect(&harness).expect("the File column has an Exit item");
            assert!(exit.max.y <= 480.0 * 100.0 / percent as f32, "{percent}: Exit is wholly on screen, at {exit:?}");
            let over = egui::pos2(exit.center().x, exit.min.y - 12.0);
            for code in codes {
                for down in [false, true] {
                    for _ in 0..12 {
                        for code in codes {
                            if let Some(row) = page_row(&harness, code) {
                                assert!(!row.intersects(exit), "{percent}: {code} at {row:?}, Exit at {exit:?}");
                            }
                        }
                        if page_row(&harness, code).is_some_and(|row| row.height() > 20.0) {
                            break;
                        }
                        harness.event(egui::Event::PointerMoved(over));
                        harness.event(egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            source: egui::MouseWheelSource::Wheel,
                            delta: egui::vec2(0.0, if down { -40.0 } else { 60.0 }),
                            phase: egui::TouchPhase::Move,
                            modifiers: egui::Modifiers::NONE,
                        });
                        harness.run_steps(8);
                    }
                }
                let row = page_row(&harness, code).unwrap_or_else(|| panic!("{percent}: {code} can be scrolled into view"));
                click_at(&mut harness, row.center());
                let shown = harness.state();
                let page = if shown.ui.backstage_page == "options" { shown.options.section.code() } else { shown.ui.backstage_page.as_str() };
                assert_eq!((page, shown.quit_requested), (code, false), "{percent}");
            }
            click_at(&mut harness, egui::pos2(exit.center().x, exit.min.y + 2.0));
            assert!(harness.state().quit_requested, "{percent}: the top of Exit quits");
            assert_eq!(harness.state().ui.backstage_page, "about", "{percent}: and opens no page");
        }
    }

    /// Exit has a name and a role for a screen reader.
    #[test]
    fn exit_is_a_named_button_for_screen_readers() {
        use egui_kittest::kittest::Queryable;
        let mut harness = window(app());
        harness.state_mut().execute("ui.backstage", json!({"value": true})).unwrap();
        harness.run_steps(2);
        let _ = harness.get_by_role_and_label(egui::accesskit::Role::Button, "Exit");
    }
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use super::*;

    /// A browser page has no app to quit, so the browser build's File column has no Exit item.
    #[test]
    fn the_browser_build_has_no_exit_item() {
        let mut harness = window(app());
        harness.state_mut().execute("ui.backstage", json!({"value": true})).unwrap();
        harness.run_steps(2);
        assert!(exit_rect(&harness).is_none(), "the browser build has no Exit item");
    }
}
