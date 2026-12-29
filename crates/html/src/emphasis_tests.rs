// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! `*bold*` and `_italic_` in plain text: what is drawn so, and what stays as it was written.

use super::{Span, mail_text_blocks, text_blocks};

/// The paragraphs, bold in `<b>` and italic in `<i>`, links in brackets.
fn drawn(text: &str) -> String {
    let one = |s: &Span| {
        let mut out = if s.link.is_some() { format!("[{}]", s.text) } else { s.text.clone() };
        if s.italic {
            out = format!("<i>{out}</i>");
        }
        if s.bold {
            out = format!("<b>{out}</b>");
        }
        out
    };
    mail_text_blocks(text).iter().map(|b| b.spans.iter().map(one).collect::<String>()).collect::<Vec<_>>().join("|")
}

#[test]
fn marked_words_are_bold_and_italic() {
    for (text, want) in [
        ("*Avery Quinn*\nFinance Manager", "<b>Avery Quinn</b>\nFinance Manager"),
        ("Read _this_ first.", "Read <i>this</i> first."),
        ("*Now*, (_later_) and \"*never*\"!", "<b>Now</b>, (<i>later</i>) and \"<b>never</b>\"!"),
        ("*_both_* and _*both*_", "<b><i>both</i></b> and <b><i>both</i></b>"),
        ("*a heading that\nruns on*", "<b>a heading that\nruns on</b>"),
        ("*see www.example.org*", "<b>see </b><b>[www.example.org]</b>"),
        ("*one* *two*", "<b>one</b> <b>two</b>"),
        ("*Überschrift*: שלום *דנה*", "<b>Überschrift</b>: שלום <b>דנה</b>"),
        ("> *quoted*", "<b>quoted</b>"),
        ("a * b, then *c*", "a * b, then <b>c</b>"),
    ] {
        assert_eq!(drawn(text), want, "{text:?}");
    }
}

#[test]
fn what_is_no_emphasis_stays_as_it_was_written() {
    for text in [
        "2 * 3 * 4",
        "2*3*4",
        "*.txt and *.doc",
        "* one\n* two",
        "snake_case_name and __init__",
        "**strong** and ***",
        "______",
        "5* hotel, 4* food",
        "price* and terms*",
        "*open",
        "*first paragraph\n\nsecond*",
        "/usr/_lib_/x",
        "a=*b*",
        "https://example.org/_a_/*b*",
        "* * *",
    ] {
        assert_eq!(mail_text_blocks(text), text_blocks(text), "{text:?}");
    }
    let long = format!("*{}*", "word ".repeat(100).trim_end());
    assert_eq!(mail_text_blocks(&long), text_blocks(&long), "a page isn't one emphasis");
}

/// Nothing but the marks goes, and a text of nothing but marks is read in one pass.
#[test]
fn only_marks_are_ever_left_out() {
    let letters = |spans: &[Span]| spans.iter().flat_map(|s| s.text.chars()).filter(|c| !matches!(c, '*' | '_')).collect::<String>();
    for seed in 0..4000_u32 {
        let mut n = seed.wrapping_mul(2_654_435_761);
        let text: String = (0..14)
            .map(|_| {
                n = n.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                ['*', '_', 'a', ' ', '\n', 'é', '.', '@', 'w', '('].get((n >> 16) as usize % 10).copied().unwrap_or(' ')
            })
            .collect();
        let (was, is) = (text_blocks(&text), mail_text_blocks(&text));
        assert_eq!(was.len(), is.len(), "{text:?}");
        for (was, is) in was.iter().zip(&is) {
            assert_eq!(letters(&was.spans), letters(&is.spans), "{text:?}");
        }
    }
    for text in ["*a ".repeat(100_000), "*_".repeat(100_000), "*a* ".repeat(100_000)] {
        assert!(!mail_text_blocks(&text).is_empty());
    }
}
