// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #2166: the text of attachments' contents as a part of its own.

use crate::Message;
use crate::words::{ALL, ATTACHMENT_TEXT, texts_full, texts_with};

/// Extracted attachment text is a piece of its own under [`ATTACHMENT_TEXT`]; without it a
/// message reads as it always did.
#[test]
fn texts_full_names_attachment_text_apart() {
    let m =
        Message { subject: "Plan".into(), attachments: vec![crate::Attachment::new("plan.pdf", "application/pdf", vec![1])], ..Default::default() };
    let attexts = vec!["Mietvertrag Timelkam".to_string()];
    let mut seen = Vec::new();
    texts_full(&m, "", "", &attexts, |field, text| {
        seen.push((field, text.to_string()));
        false
    });
    assert_eq!(seen.last(), Some(&(ATTACHMENT_TEXT, "Mietvertrag Timelkam".to_string())));
    assert_eq!(seen.iter().filter(|(f, _)| *f == ATTACHMENT_TEXT).count(), 1);
    // Without extracted text the message reads as it always did.
    let mut old = Vec::new();
    texts_with(&m, "", "", |field, text| {
        old.push((field, text.to_string()));
        false
    });
    assert!(!old.iter().any(|(f, _)| *f == ATTACHMENT_TEXT));
    const { assert!(ALL & ATTACHMENT_TEXT != 0) };
}
