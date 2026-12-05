// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message with more attachments than its header has room for: the list scrolls in a part of
//! the pane of its own, and the body keeps the rest of the pane (#2386).

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, TouchPhase};
use mailcraft_model::Attachment;

use super::attachment_key;
use super::tests::{app_with, select, web_message, window};
use crate::people_view::testing::Window;

const HEIGHT: f32 = 800.0;

fn files(n: usize) -> Vec<Attachment> {
    (0..n).map(|i| Attachment::new(format!("Quarterly report, part {i:02}.pdf"), "application/pdf", b"%PDF-1.4".to_vec())).collect()
}

/// A window on one message with `n` attachments, selected; its id.
fn window_with(n: usize) -> (Window, u64) {
    let mut m = web_message(0, "reports@harbor-books.example", "All the reports", &[]);
    m.attachments = files(n);
    let (app, ids) = app_with(vec![m]);
    let mut h = window(app, (1280.0, HEIGHT));
    select(&mut h, ids[0]);
    (h, ids[0])
}

fn item(h: &Window, id: u64, index: usize) -> egui::Rect {
    h.state().hit.rect("attachment", attachment_key(id, index)).unwrap_or_else(|| panic!("no attachment {index}"))
}

/// The wheel turned over `at`, far enough to reach the end of anything there.
fn scroll_down(h: &mut Window, at: egui::Pos2) {
    h.input_mut().events.push(Event::PointerMoved(at));
    for _ in 0..12 {
        h.input_mut().events.push(Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -2000.0),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        });
        h.run_steps(2);
    }
    h.run_steps(30);
}

/// Eighty files would fill the header past the bottom of the window, and the body with them: the
/// list keeps to a part of the pane, scrolls there to its last file, and the body keeps the rest.
#[test]
fn a_long_list_of_attachments_scrolls_and_the_body_keeps_its_room() {
    let n = 80;
    let (mut h, id) = window_with(n);
    let first = item(&h, id, 0);
    assert!(first.max.y < HEIGHT / 2.0, "the first file is in the header: {first:?}");
    scroll_down(&mut h, first.center());
    let last = item(&h, id, n - 1);
    assert!(last.min.y > first.min.y, "the files are laid out downwards: {first:?} {last:?}");
    assert!(last.max.y <= HEIGHT - 300.0, "the last file is reached in the list's own part, above the body: {last:?}");
}

/// A few files take only the room they need: nothing scrolls, and they are where they were.
#[test]
fn a_few_attachments_take_only_their_room_and_nothing_scrolls() {
    let (mut h, id) = window_with(3);
    let before: Vec<egui::Rect> = (0..3).map(|i| item(&h, id, i)).collect();
    scroll_down(&mut h, before[0].center());
    let after: Vec<egui::Rect> = (0..3).map(|i| item(&h, id, i)).collect();
    assert_eq!(before, after, "a short list has nothing to scroll");
    assert!(before.iter().all(|r| r.max.y < HEIGHT / 2.0), "{before:?}");
}
