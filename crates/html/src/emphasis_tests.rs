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
        ("*Now!* _Really?!_ *Wait...*", "<b>Now!</b> <i>Really?!</i> <b>Wait...</b>"),
        ("*\u{bf}Ahora?* *_Now!_*", "<b>\u{bf}Ahora?</b> <b><i>Now!</i></b>"),
        ("*see https://example.org/*", "<b>see </b><b>[https://example.org/]</b>"),
        ("*Total = 5*", "<b>Total = 5</b>"),
        // No space stands between the words, or before what is added to a name.
        ("*重要*请在周五前回复。 *明天*見", "<b>重要</b>请在周五前回复。 <b>明天</b>見"),
        ("*明日*の会議、*カメラ*を", "<b>明日</b>の会議、<b>カメラ</b>を"),
        ("*내일*은 *พรุ่งนี้*ครับ", "<b>내일</b>은 <b>พรุ่งนี้</b>ครับ"),
        // An emoji with its variation selector or skin tone is no word the mark stands inside.
        ("\u{2764}\u{fe0f}*Important*", "\u{2764}\u{fe0f}<b>Important</b>"),
        ("\u{1f44b}\u{1f3fd}_hello_", "\u{1f44b}\u{1f3fd}<i>hello</i>"),
        ("\u{1f468}\u{200d}\u{1f469}*both*", "\u{1f468}\u{200d}\u{1f469}<b>both</b>"),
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
        "数量*单价*折扣 _报告_最终",
        "**strong** and ***",
        "______",
        "5* hotel, 4* food",
        "price* and terms*",
        "*open",
        "*first paragraph\n\nsecond*",
        "/usr/_lib_/x",
        "_report_.pdf",
        "copy *report*.txt here",
        "_report_-final.pdf",
        "_a_.-b",
        "*mail*.example.org",
        "a=*b*",
        "https://example.org/_a_/*b*",
        "* * *",
        "*_*_",
        "_*_*",
        "* _ *_",
        "cafe\u{301}_report_",
        "_report_\u{301}",
        "\u{915}\u{93c}_report_",
        "_report_\u{93f}",
        "copy *.* to the stick",
        "count(*) and sum(*)",
        "git add *.rs *.toml src/*",
        "ls src/* lib/*",
        "*(a)* and _-b-_",
        "_count = count_;",
    ] {
        assert_eq!(mail_text_blocks(text), text_blocks(text), "{text:?}");
    }
    let long = format!("*{}*", "word ".repeat(100).trim_end());
    assert_eq!(mail_text_blocks(&long), text_blocks(&long), "a page isn't one emphasis");
}

#[test]
fn the_length_of_one_emphasis_is_counted_in_characters() {
    let of = |letters: usize| mail_text_blocks(&format!("*{}*", "\u{431}".repeat(letters))).remove(0).spans;
    assert!(of(399)[0].bold && !of(399)[0].text.contains('*'));
    assert!(!of(400)[0].bold && of(400)[0].text.starts_with('*'));
}

/// The pieces a message is cut into are what a phone counts: a text full of marks stays as it is
/// written, whole, and a paragraph after it that has a few is still read.
#[test]
fn a_text_full_of_marks_is_not_cut_into_pieces() {
    let text = format!("{}\n\n*Now*.", "*a* ".repeat(30_000));
    let (was, is) = (text_blocks(&text), mail_text_blocks(&text));
    assert_eq!(was[0], is[0]);
    assert!(is.iter().flat_map(|b| &b.spans).any(|s| s.bold && s.text == "Now"));
    assert!(is.iter().map(|b| b.spans.len()).sum::<usize>() < 100);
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

/// However long the name or the address is that a mark is part of.
#[test]
fn a_mark_inside_a_long_name_or_address_is_part_of_it() {
    for text in [
        format!("_report_-{}.pdf", "a".repeat(101)),
        format!("https://example.org/{}(_keep_)", "x".repeat(2050)),
        format!("See www.example.org/{}(*keep*)", "x".repeat(2050)),
    ] {
        assert_eq!(mail_text_blocks(&text), text_blocks(&text), "{}", &text[..20]);
    }
    let spans = mail_text_blocks(&format!("*Now*: https://example.org/{} _then_.", "x".repeat(2050))).remove(0).spans;
    assert!(spans.iter().any(|s| s.bold && s.text == "Now") && spans.iter().any(|s| s.italic && s.text == "then"));
    let spans = mail_text_blocks("*Now* a.b _c_.d *then* https://example.org/a_b _x_").remove(0).spans;
    let marked: Vec<&str> = spans.iter().filter(|s| s.bold || s.italic).map(|s| s.text.as_str()).collect();
    assert_eq!(marked, ["Now", "then", "x"], "a name or an address says nothing of the words around it");
    let both = mail_text_blocks("*_both_*").remove(0).spans;
    assert!(both.len() == 1 && both[0].bold && both[0].italic && both[0].text == "both");
}
