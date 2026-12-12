// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An agent's question that nobody answers in time: the agent is told it went unanswered and
//! may be asked again, the owner sees that it went by, and a question coming up while the window
//! is behind another asks for the owner's attention once. The mail is the invented sample.

use egui::{RawInput, UserAttentionType, ViewportCommand, ViewportId};
use mailcraft_engine::Session;
use serde_json::{Value, json};

use super::*;

const NOW: i64 = 1_791_993_600;

fn app() -> MailApp {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), crate::Services::default());
    app.autosave = false;
    app
}

/// An agent asks to send the message being written; the channel its answer comes on.
fn ask_to_send(app: &mut MailApp) -> std::sync::mpsc::Receiver<Value> {
    app.execute("mail.new", json!({"to": "someone@example.org", "subject": "Quarterly figures"})).unwrap();
    let (req, rx) = ControlRequest::new("engine.execute", json!({"command": "compose.send"}));
    let req = req.from_agent(vec![]);
    let out = crate::control::handle(app, &egui::Context::default(), &req);
    assert!(matches!(out, Outcome::Pending), "the owner is asked first");
    rx
}

/// One frame of the question over the window, in front (`focused`) or not: what it asked of the
/// window.
fn frame(ctx: &egui::Context, app: &mut MailApp, focused: bool) -> Vec<ViewportCommand> {
    let out = ctx.run_ui(RawInput { focused, ..Default::default() }, |ui| show(app, ui.ctx()));
    let commands = out.viewport_output.get(&ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default();
    out.drop_without_applying_deltas();
    commands
}

fn calls(commands: &[ViewportCommand]) -> usize {
    commands.iter().filter(|c| matches!(c, ViewportCommand::RequestUserAttention(UserAttentionType::Informational))).count()
}

#[test]
fn an_unanswered_question_tells_the_agent_it_may_ask_again() {
    let mut a = app();
    let rx = ask_to_send(&mut a);
    expire(&mut a, crate::now_ms() + WAIT_MS + 1.0);
    let said = rx.try_recv().unwrap();
    assert_eq!((said["ok"].as_bool(), said["expired"].as_bool()), (Some(false), Some(true)), "{said}");
    let error = said["error"].as_str().unwrap();
    assert!(error.contains("`compose.send`") && error.contains("within 50 seconds"), "{error}");
    assert!(error.contains("nothing was done") && error.contains("you can ask again"), "{error}");
    assert!(a.asking.is_empty());
    let status = a.status_msg.as_ref().map(|(s, _)| s.as_str()).unwrap_or_default();
    assert!(status.contains("went unanswered") && status.contains("can ask again"), "the owner sees it went by: {status}");
    assert!(a.session.compose.is_some(), "nothing was sent");
}

#[test]
fn a_question_answered_in_time_tells_the_owner_nothing_more() {
    let mut a = app();
    let rx = ask_to_send(&mut a);
    expire(&mut a, crate::now_ms() + WAIT_MS - 1_000.0);
    assert!(rx.try_recv().is_err(), "still waiting");
    answer(&mut a, false);
    assert!(rx.try_recv().unwrap().get("expired").is_none(), "a no isn't an expiry");
    assert!(a.status_msg.as_ref().is_none_or(|(s, _)| !s.contains("went unanswered")));
}

#[test]
fn a_question_asks_for_the_owner_once_while_the_window_is_behind() {
    let ctx = egui::Context::default();
    let mut a = app();
    let _rx = ask_to_send(&mut a);
    assert_eq!(calls(&frame(&ctx, &mut a, false)), 1, "the taskbar button asks for the owner");
    assert_eq!(calls(&frame(&ctx, &mut a, false)), 0, "once for each question");
    answer(&mut a, false);
    // The next question asks again.
    let _rx = ask_to_send(&mut a);
    assert_eq!(calls(&frame(&ctx, &mut a, false)), 1);
    answer(&mut a, false);
    // With the window in front, the question itself is enough.
    let _rx = ask_to_send(&mut a);
    assert_eq!(calls(&frame(&ctx, &mut a, true)), 0);
    assert_eq!(calls(&frame(&ctx, &mut a, false)), 0, "and it doesn't ask later for the same question");
}
