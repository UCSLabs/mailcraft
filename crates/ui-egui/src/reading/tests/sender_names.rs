// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #454: the reading pane's From line shows a sender's name as names are shown: one that shows
//! nothing gives way to the address, shown once, and one with a line break in it is one line. The
//! people are made up.

use egui_kittest::kittest::Queryable as _;
use mailcraft_model::{Address, Message};

use super::{app_with, message, select, window};

fn from(n: usize, name: &str, email: &str) -> Message {
    Message {
        from: Address { name: name.into(), email: email.into() },
        ..message(n, ("A Sender", email), "Your invoice", None, "Please pay.".into())
    }
}

#[test]
fn a_name_that_shows_nothing_gives_way_to_the_address() {
    let (app, ids) = app_with(vec![from(0, "\u{200b}\u{202e}\u{3164}", "billing@pay.example"), from(1, "Dana\nLevi\u{200b}", "dana@example.org")]);
    let mut harness = window(app, (1280.0, 800.0));
    select(&mut harness, ids[0]);
    // The address in the name's place, and not again beside it.
    assert!(harness.query_by_label("billing@pay.example").is_some());
    assert!(harness.query_by_label("<billing@pay.example>").is_none());
    select(&mut harness, ids[1]);
    assert!(harness.query_by_label("Dana Levi").is_some());
    assert!(harness.query_by_label("<dana@example.org>").is_some());
}
