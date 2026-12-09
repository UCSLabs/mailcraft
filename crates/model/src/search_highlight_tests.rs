// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Search highlights in the subject and preview.

use super::{BODY, Query, SUBJECT};

fn marked<'a>(query: &str, text: &'a str, field: u8) -> Vec<&'a str> {
    Query::parse(query).found_spans(text, field).into_iter().map(|range| &text[range]).collect()
}

#[test]
fn highlights_follow_the_term_fields_and_ignore_exclusions() {
    let text = "Atlas Roadmap draft";
    let query = "subject:atlas body:roadmap -draft";
    assert_eq!(marked(query, text, SUBJECT), ["Atlas"]);
    assert_eq!(marked(query, text, BODY), ["Roadmap"]);
    assert_eq!(marked("atlas", text, BODY), ["Atlas"]);
}

#[test]
fn phrases_highlight_only_consecutive_matches() {
    let subject = "Budget draft, then budget reviewed. Review the budget.";
    assert_eq!(marked(r#"subject:"budget review""#, subject, SUBJECT), ["budget review"]);
    assert_eq!(marked("budget", subject, SUBJECT), ["Budget", "budget", "budget"]);
}

#[test]
fn kana_highlights_include_combining_marks_and_keep_adjacent_kana_separate() {
    let text = "か\u{3099}か";
    assert_eq!(marked("か", text, SUBJECT), ["か\u{3099}", "か"]);
    assert!(marked(r#"subject:"かか""#, text, SUBJECT).is_empty());
}

#[test]
fn a_long_word_highlights_only_its_folded_prefix() {
    let word = "a".repeat(100_000);
    let text = format!("{word}\u{0301}");
    let prefix = "a".repeat(crate::words::MAX_WORD);
    assert_eq!(marked(&prefix, &text, SUBJECT), [prefix.as_str()]);
}
