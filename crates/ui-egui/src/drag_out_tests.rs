// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Messages dragged out of the window are written as `.eml` files once the pointer is outside it.

use egui::{Event, Modifiers, PointerButton, Pos2, pos2};
use mailcraft_engine::Session;

use crate::mail_view::MessageDrag;
use crate::{MailApp, Services};

const NOW: i64 = 1_791_993_600;

/// A drag out has one folder for every run, so the tests that write in it take turns.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn app() -> MailApp {
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    a.autosave = false;
    a
}

/// One frame of an 800 × 600 window with `events`.
fn frame(ctx: &egui::Context, events: Vec<Event>, then: impl FnOnce(&egui::Context)) {
    let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))), events, ..Default::default() };
    let mut then = Some(then);
    ctx.run_ui(raw, |ui| {
        if let Some(then) = then.take() {
            then(ui.ctx());
        }
    })
    .drop_without_applying_deltas();
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

/// The window with a press inside it and a message being dragged, the pointer then at `to`.
fn dragging(a: &MailApp, ctx: &egui::Context, to: Pos2) {
    let id = a.session.mailbox.messages.values().find(|m| !m.draft && !m.subject.trim().is_empty()).map(|m| m.id).expect("sample mail");
    frame(ctx, vec![Event::PointerMoved(pos2(100.0, 100.0)), button(pos2(100.0, 100.0), true)], |ctx| {
        egui::DragAndDrop::set_payload(ctx, MessageDrag(vec![id]));
    });
    frame(ctx, vec![Event::PointerMoved(to)], |_| {});
}

#[test]
fn while_the_pointer_is_inside_the_window_nothing_is_written() {
    let (mut a, ctx) = (app(), egui::Context::default());
    dragging(&a, &ctx, pos2(300.0, 300.0));
    frame(&ctx, vec![], |ctx| assert!(a.take_drag_out(ctx).is_none()));
    assert!(egui::DragAndDrop::has_payload_of_type::<MessageDrag>(&ctx), "the drag inside the window goes on");
}

#[test]
fn a_pointer_that_leaves_the_window_with_the_button_down_takes_the_message_as_an_eml() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (mut a, ctx) = (app(), egui::Context::default());
    dragging(&a, &ctx, pos2(2000.0, 300.0));
    let mut taken = None;
    frame(&ctx, vec![], |ctx| taken = a.take_drag_out(ctx));
    let out = taken.expect("written");
    assert_eq!(out.files.len(), 1);
    let file = &out.files[0];
    assert_eq!(file.extension().and_then(|e| e.to_str()), Some("eml"));
    let bytes = std::fs::read(file).expect("the file is there");
    let text = String::from_utf8_lossy(&bytes);
    assert!(text.contains("Subject:") && text.contains("From:"), "it is a message: {text:.200}");
    assert!(!egui::DragAndDrop::has_payload_of_type::<MessageDrag>(&ctx), "the drag inside the window is over");
    let folder = out.folder.clone();
    out.remove();
    assert!(!folder.exists(), "the folder goes with the drag");
}

#[test]
fn more_messages_than_the_most_are_left_out_and_the_status_bar_says_so() {
    let _turn = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let (mut a, ctx) = (app(), egui::Context::default());
    let id = a.session.mailbox.messages.values().find(|m| !m.draft && !m.subject.trim().is_empty()).map(|m| m.id).expect("sample mail");
    frame(&ctx, vec![Event::PointerMoved(pos2(100.0, 100.0)), button(pos2(100.0, 100.0), true)], |ctx| {
        egui::DragAndDrop::set_payload(ctx, MessageDrag(vec![id; 21]));
    });
    frame(&ctx, vec![Event::PointerMoved(pos2(2000.0, 300.0))], |_| {});
    let mut taken = None;
    frame(&ctx, vec![], |ctx| taken = a.take_drag_out(ctx));
    let out = taken.expect("the first twenty are written");
    assert_eq!(out.files.len(), 20);
    assert!(a.status_msg.as_ref().is_some_and(|(said, _)| said.contains("couldn't be dragged out")), "the 21st is not dropped in silence");
    out.remove();
}

#[test]
fn nothing_is_written_when_no_message_is_dragged() {
    let (mut a, ctx) = (app(), egui::Context::default());
    frame(&ctx, vec![Event::PointerMoved(pos2(100.0, 100.0)), button(pos2(100.0, 100.0), true)], |_| {});
    frame(&ctx, vec![Event::PointerMoved(pos2(2000.0, 300.0))], |_| {});
    frame(&ctx, vec![], |ctx| assert!(a.take_drag_out(ctx).is_none()));
}
