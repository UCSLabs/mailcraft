// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The card look's quoted original under a reply: where it starts, and the names of its header
//! lines.

use mailcraft_model::rich::{LINE_BREAK, Paragraph, Run};

use super::{Layout, LayoutKey, header_name_len, quote_opening};
use crate::fonts::Chooser;
use crate::theme::{Tokens, semibold};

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

#[test]
fn a_quoted_header_keeps_its_bold_label_and_manual_line_break() {
    let paragraph = para(&format!("From: Élodie{LINE_BREAK}suite"));
    let tokens = Tokens::light();
    let ctx = egui::Context::default();
    ctx.run_ui(egui::RawInput::default(), |ui| {
        let laid = Layout::default().lay(ui.ctx(), &paragraph, 0, LayoutKey::at(false, true), true, &[], &tokens, 240.0, &mut Chooser::none());
        let job = &laid.galley.job;
        let label = job.sections.first().unwrap();
        let value = job.sections.get(1).unwrap();
        assert_eq!(job.text, "From: Élodie\nsuite");
        assert_eq!(laid.galley.rows.len(), 2);
        assert_eq!(laid.chars, job.text.chars().count());
        assert_eq!(job.text.get(label.byte_range.start.0..label.byte_range.end.0), Some("From:"));
        assert_eq!(label.format.font_id, semibold(label.format.font_id.size));
        assert_eq!(value.format.color, tokens.text_dim);
    })
    .textures_delta
    .clear();
}

/// The opening line is found as the paragraph reads, whatever runs it is in and with white space
/// round it; a paragraph that only starts or ends with it is not one.
#[test]
fn the_opening_line_is_read_across_runs_and_only_whole() {
    let split = Paragraph {
        runs: vec![
            Run { text: "  -----Original ".to_string(), ..Default::default() },
            Run { text: "Message-----\t".to_string(), ..Default::default() },
        ],
        ..Default::default()
    };
    assert_eq!(quote_opening(&[para("Hi"), split]), Some(1));
    assert_eq!(quote_opening(&[para("-----Original Message----- and more")]), None);
    assert_eq!(quote_opening(&[para("See -----Original Message-----")]), None);
    assert_eq!(quote_opening(&[para("-----Original Message----")]), None, "one dash short");
    assert_eq!(quote_opening(&[para("   ")]), None);
    assert_eq!(quote_opening(&[Paragraph::default()]), None);
}
