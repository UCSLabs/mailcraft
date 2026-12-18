// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use egui_kittest::kittest::Queryable;

use crate::streamer::{Drag, hides};

fn on(names: &[&str]) -> Vec<Option<String>> {
    names.iter().map(|n| Some(n.to_string())).collect()
}

#[test]
fn off_until_a_monitor_is_named() {
    assert!(!hides("", true, &on(&["DP-1"]), Drag::None));
    assert!(!hides("", true, &[], Drag::Moving));
}

#[test]
fn only_while_a_screen_is_shared() {
    assert!(!hides("DP-1", false, &on(&["DP-1"]), Drag::Moving));
    assert!(hides("DP-1", true, &on(&["DP-1"]), Drag::None));
}

#[test]
fn another_monitor_shows_the_mail() {
    assert!(!hides("DP-1", true, &on(&["DP-3"]), Drag::None));
}

#[test]
fn partly_on_the_streamed_monitor_hides() {
    assert!(hides("DP-1", true, &on(&["DP-3", "DP-1"]), Drag::None));
}

#[test]
fn a_monitor_without_a_name_or_none_known_hides() {
    assert!(hides("DP-1", true, &[Some("DP-3".into()), None], Drag::None));
    assert!(hides("DP-1", true, &[], Drag::None));
}

#[test]
fn a_move_hides_before_it_starts() {
    assert!(hides("DP-1", true, &on(&["DP-3"]), Drag::Asked));
    assert!(hides("DP-1", true, &on(&["DP-3"]), Drag::Moving));
}

/// The whole window while it hides: the canvas's words, nothing of the mailbox, and a title
/// with no account in it, which is what a taskbar's preview of the window shows.
#[test]
fn hiding_shows_no_account_and_a_bare_title() {
    use crate::MailApp;
    use mailcraft_engine::Session;
    const NOW: i64 = 1_791_993_600;
    let app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), crate::Services::default());
    let account = app.session.mailbox.accounts.first().map(|a| a.email.clone()).unwrap();
    assert!(!account.is_empty());
    let mut h =
        egui_kittest::Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
            |ui, app: &mut MailApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    h.run_steps(4);
    assert!(h.state().sent_title.ends_with(" - MailCraft"));
    assert!(h.query_by_label("Streamer mode is on").is_none());
    h.state_mut().streamer_hides = true;
    h.run_steps(3);
    assert_eq!(h.state().sent_title, "MailCraft");
    h.get_by_label("Streamer mode is on");
    assert_eq!(h.query_all_by_label_contains(&account).count(), 0);
    assert!(h.query_by_label("Inbox").is_none());
    // And back when it ends.
    h.state_mut().streamer_hides = false;
    h.run_steps(3);
    assert!(h.query_by_label("Streamer mode is on").is_none());
    assert!(h.state().sent_title.ends_with(" - MailCraft"));
    // Shown on another monitor while a screen is shared: the mail, under a bare title.
    h.state_mut().streamer_casting = true;
    h.run_steps(3);
    assert_eq!(h.state().sent_title, "MailCraft");
    assert!(h.query_by_label("Streamer mode is on").is_none());
    h.state_mut().streamer_casting = false;
    h.run_steps(3);
    assert!(h.state().sent_title.ends_with(" - MailCraft"));
}
