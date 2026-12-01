// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The card look's quoted original under a reply: where it starts, and the names of its header
//! lines.

use mailcraft_model::rich::{Paragraph, Run};

use super::{header_name_len, quote_opening};

fn para(text: &str) -> Paragraph {
    Paragraph { runs: vec![Run { text: text.to_string(), ..Default::default() }], ..Default::default() }
}

/// The card look draws a reply's quoted original as a block from its opening line on, the
/// names of its header lines in bold.
#[test]
fn the_quoted_original_starts_at_its_opening_line_and_names_its_header_lines() {
    let paragraphs = [para("Thanks"), para(""), para("-----Original Message-----"), para("From: Maya <maya@lumen.example>"), para("Hi")];
    assert_eq!(quote_opening(&paragraphs), Some(2));
    assert_eq!(quote_opening(&paragraphs[..2]), None, "no original, no block");
    assert_eq!(header_name_len(&para("From: Maya")), "From:".len());
    assert_eq!(header_name_len(&para("Subject: Plans")), "Subject:".len());
    assert_eq!(header_name_len(&para("Hi both")), 0);
}
