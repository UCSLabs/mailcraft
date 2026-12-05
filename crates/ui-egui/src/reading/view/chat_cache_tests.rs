// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The chat bubbles' cache: a full cache keeps a finished layout another bubble still wears this
//! frame, while expired layouts and the cap still bound what is kept (#1907).

use std::sync::Arc;

use mailcraft_html::Env;
use mailcraft_model::Message;

use super::{KEPT_IN_CHAT, Place, Store};

fn message(id: u64) -> Arc<Message> {
    Arc::new(Message { id, ..Default::default() })
}

/// Fill the cache with [`KEPT_IN_CHAT`] finished chat layouts, all last touched in `frame`.
fn filled_cache(frame: u64) -> Store {
    let mut store = Store::default();
    for id in 1..=KEPT_IN_CHAT as u64 {
        let message = message(id);
        let entry = store.entry(&message, Place::Chat(id), frame, false, Env::default()).unwrap();
        entry.laid.done = true;
        entry.laid.size = egui::vec2(320.0, 480.0);
    }
    assert_eq!(store.entries.len(), KEPT_IN_CHAT);
    store
}

#[test]
fn a_full_cache_keeps_a_layout_the_previous_frame_drew() {
    let mut store = filled_cache(10);

    // A new bubble is inserted before the old ones are drawn this frame: the cache is full, but
    // every layout in it was on screen last frame and may be drawn again later this one.
    let new = message(1_000);
    store.entry(&new, Place::Chat(1_000), 11, false, Env::default()).unwrap();
    assert_eq!(store.entries.len(), KEPT_IN_CHAT + 1, "a full chat cache grows by one rather than evicting a layout a bubble still wears");

    // The old bubble is drawn later this frame: its finished layout is still there to paint.
    let old = message(1);
    let entry = store.entry(&old, Place::Chat(1), 11, false, Env::default()).unwrap();
    assert!(entry.laid.done, "the old bubble must not be laid out again");
    assert_eq!(entry.laid.size, egui::vec2(320.0, 480.0));
}

#[test]
fn a_chat_layout_untouched_for_more_than_eight_frames_is_dropped() {
    let mut store = filled_cache(10);

    let new = message(1_000);
    store.entry(&new, Place::Chat(1_000), 19, false, Env::default()).unwrap();
    assert_eq!(store.entries.len(), 1, "the expired chat layouts go before the cap is counted");
    assert!(store.entries.iter().any(|e| e.message.id == 1_000));
}

#[test]
fn a_chat_layout_two_frames_old_makes_room_for_a_new_one() {
    let mut store = filled_cache(10);

    let new = message(1_000);
    store.entry(&new, Place::Chat(1_000), 12, false, Env::default()).unwrap();
    assert_eq!(store.entries.len(), KEPT_IN_CHAT, "the cap holds once a layout is old enough");
    assert!(store.entries.iter().any(|e| e.message.id == 1_000));
    assert!(!store.entries.iter().any(|e| e.message.id == 1), "the oldest finished layout goes first");
}
