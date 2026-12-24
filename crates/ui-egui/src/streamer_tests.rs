// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use egui_kittest::kittest::Queryable;

use crate::streamer::{Drag, hides};

fn on(names: &[&str]) -> Vec<Option<String>> {
    names.iter().map(|n| Some(n.to_string())).collect()
}

/// The monitors connected in these tests.
fn both() -> Vec<String> {
    vec!["DP-1".into(), "DP-3".into()]
}

#[test]
fn a_named_monitor_that_isnt_connected_hides_everywhere() {
    // A dock brought DP-1 back as DP-5: which one is streamed can't be told.
    let now = vec!["DP-5".to_string(), "DP-3".to_string()];
    assert!(hides("DP-1", true, &on(&["DP-3"]), &now, Drag::None));
    assert!(!hides("DP-1", false, &on(&["DP-3"]), &now, Drag::None));
}

#[test]
fn off_until_a_monitor_is_named() {
    assert!(!hides("", true, &on(&["DP-1"]), &both(), Drag::None));
    assert!(!hides("", true, &[], &both(), Drag::Moving));
}

#[test]
fn only_while_a_screen_is_shared() {
    assert!(!hides("DP-1", false, &on(&["DP-1"]), &both(), Drag::Moving));
    assert!(hides("DP-1", true, &on(&["DP-1"]), &both(), Drag::None));
}

#[test]
fn another_monitor_shows_the_mail() {
    assert!(!hides("DP-1", true, &on(&["DP-3"]), &both(), Drag::None));
}

#[test]
fn partly_on_the_streamed_monitor_hides() {
    assert!(hides("DP-1", true, &on(&["DP-3", "DP-1"]), &both(), Drag::None));
}

#[test]
fn a_monitor_without_a_name_or_none_known_hides() {
    assert!(hides("DP-1", true, &[Some("DP-3".into()), None], &both(), Drag::None));
    assert!(hides("DP-1", true, &[], &both(), Drag::None));
}

#[test]
fn a_move_hides_before_it_starts() {
    assert!(hides("DP-1", true, &on(&["DP-3"]), &both(), Drag::Asked));
    assert!(hides("DP-1", true, &on(&["DP-3"]), &both(), Drag::Moving));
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
    let ctx = h.ctx.clone();
    assert!(crate::control::inspect(h.state_mut(), &ctx)["items"].as_array().is_some_and(|i| !i.is_empty()));
    h.state_mut().streamer_hides = true;
    h.run_steps(3);
    assert_eq!(h.state().sent_title, "MailCraft");
    h.get_by_label("Streamer mode is on");
    assert_eq!(h.query_all_by_label_contains(&account).count(), 0);
    assert!(h.query_by_label("Inbox").is_none());
    // Nothing behind the canvas for `ui.inspect` or a click to find.
    assert_eq!(crate::control::inspect(h.state_mut(), &ctx)["items"], serde_json::json!([]));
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

/// `ui.streamerScreen` sets the monitor or turns streamer mode off; a name that is no name is refused.
#[test]
fn the_command_sets_the_monitor_or_turns_it_off() {
    use crate::MailApp;
    use mailcraft_engine::Session;
    use serde_json::json;
    const NOW: i64 = 1_791_993_600;
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), crate::Services::default());
    assert_eq!(app.execute("ui.streamerScreen", json!({"value": "DP-1"})).unwrap(), json!({"value": "DP-1"}));
    assert_eq!(app.ui.streamer_screen, "DP-1");
    for junk in [json!({}), json!({"value": true}), json!({"value": "DP\n1"}), json!({"value": "x".repeat(65)})] {
        assert!(app.execute("ui.streamerScreen", junk).is_err());
    }
    assert_eq!(app.ui.streamer_screen, "DP-1");
    app.execute("ui.streamerScreen", json!({"value": ""})).unwrap();
    assert!(app.ui.streamer_screen.is_empty());
}
