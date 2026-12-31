// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message already in the mailbox whose `winmail.dat` holds its formatted text (#3691).

use mailcraft_model::Attachment;
use mailcraft_tnef::test_writer::{Prop, Writer};

use super::attachment_key;
use super::tests::{app_with, select, web_message, window};

#[test]
fn the_formatted_text_of_a_stored_winmail_dat_is_drawn_as_the_message_is_opened() {
    let html = b"<p>See <a href=\"https://harbor-books.example/a/very/long/way\">our shop</a></p>".to_vec();
    let stream = Writer::new().message_props(&[Prop::Binary(0x1013, html)]).file("figures.csv", "text/csv", b"1,2").finish();
    let mut m = web_message(0, "reports@harbor-books.example", "Figures", &[]);
    m.body.html = None;
    m.body.text = "See our shop <https://harbor-books.example/a/very/long/way>".into();
    m.attachments = vec![Attachment::new("figures.csv", "text/csv", b"1,2".to_vec()), Attachment::new("winmail.dat", "application/ms-tnef", stream)];
    let (app, ids) = app_with(vec![m]);
    let mut h = window(app, (1280.0, 800.0));
    select(&mut h, ids[0]);
    let hit = &h.state().hit;
    assert!(hit.rect("attachment", attachment_key(ids[0], 0)).is_some(), "the file");
    assert!(hit.rect("attachment", attachment_key(ids[0], 1)).is_none(), "nothing is left in the stream");
    // Drawn from the HTML, so that a reply quotes that.
    let here = h.state().session.read_as(ids[0], mailcraft_engine::ReadIn::Pane);
    assert_eq!(here.map(|read| read.1), Some(false));
    let shapes: Vec<String> =
        h.output().shapes.iter().filter_map(|s| if let egui::Shape::Text(t) = &s.shape { Some(t.galley.job.text.clone()) } else { None }).collect();
    assert!(shapes.iter().any(|t| t.contains("our shop")) && !shapes.iter().any(|t| t.contains("very/long")), "{shapes:?}");
}
