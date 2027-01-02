// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The mark of the original quoted in a message's text (#2872): it goes with the original's own
//! text through every edit, and nothing typed or pasted takes it.

use super::*;

/// The owner's two lines, a blank one, and an original of three lines, then a blank line.
const TEXT: &str = "Hi\nBye\n\nHeading\nFrom: Kit\nWords\n";
const HEADING: usize = 8;

fn body() -> RichBody {
    let mut text = RichText::from_plain(TEXT);
    text.mark_original(2..=usize::MAX);
    RichBody::new(text)
}

/// The text with `>` before each paragraph of the original.
fn shown(b: &RichBody) -> String {
    b.text().paragraphs().iter().map(|p| format!("{}{}", if p.original { ">" } else { "" }, p.text())).collect::<Vec<_>>().join("|")
}

const START: &str = "Hi|Bye||>Heading|>From: Kit|>Words|";

#[test]
fn only_the_original_is_marked_without_the_blank_lines_round_it() {
    assert_eq!(shown(&body()), START);
    let mut blank = RichText::from_plain("\n\n");
    blank.mark_original(0..=usize::MAX);
    assert!(blank.paragraphs().iter().all(|p| !p.original));
    let mut short = RichText::from_plain(TEXT);
    short.mark_original(usize::MAX..=usize::MAX);
    assert!(short.paragraphs().iter().all(|p| !p.original));
    // Up to a line of it: what is below that isn't.
    short.mark_original(2..=4);
    assert_eq!(shown(&RichBody::new(short)), "Hi|Bye||>Heading|>From: Kit|Words|");
}

#[test]
fn a_join_keeps_the_mark_with_the_originals_text() {
    // The blank line above it, then the owner's words before that.
    let mut b = body();
    b.delete(HEADING - 1, HEADING).unwrap();
    assert_eq!(shown(&b), "Hi|Bye|>Heading|>From: Kit|>Words|");
    b.delete(HEADING - 2, HEADING - 1).unwrap();
    assert_eq!(shown(&b), "Hi|>ByeHeading|>From: Kit|>Words|");
    // Undone and done again.
    assert!(b.undo() && b.undo());
    assert_eq!(shown(&b), START);
    assert!(b.redo() && b.redo());
    assert_eq!(shown(&b), "Hi|>ByeHeading|>From: Kit|>Words|");
}

#[test]
fn an_original_deleted_whole_leaves_no_mark() {
    let mut b = body();
    b.delete(HEADING, b.text().len()).unwrap();
    assert_eq!(shown(&b), "Hi|Bye||");
    let mut b = body();
    b.delete(2, b.text().len()).unwrap();
    assert_eq!(shown(&b), "Hi");
    // Its first lines alone: what is written in their place is still in the original.
    let mut b = body();
    b.delete(HEADING, HEADING + "Heading\nFrom: Kit".len()).unwrap();
    assert_eq!(shown(&b), "Hi|Bye||>|>Words|");
}

#[test]
fn lines_typed_above_and_below_it_are_the_owners() {
    let mut b = body();
    b.select(HEADING, HEADING).unwrap();
    b.type_text("\n").unwrap();
    assert_eq!(shown(&b), "Hi|Bye|||>Heading|>From: Kit|>Words|");
    let mut b = body();
    let end = HEADING + "Heading\nFrom: Kit\nWords".len();
    b.select(end, end).unwrap();
    b.type_text("\n").unwrap();
    b.type_text("PS").unwrap();
    assert_eq!(shown(&b), "Hi|Bye||>Heading|>From: Kit|>Words|PS|");
    // Cut in two, both halves are the original's.
    let mut b = body();
    b.select(HEADING + 4, HEADING + 4).unwrap();
    b.type_text("\n").unwrap();
    assert_eq!(shown(&b), "Hi|Bye||>Head|>ing|>From: Kit|>Words|");
}

#[test]
fn what_is_pasted_is_never_marked() {
    let copied = body().text().slice(HEADING, body().text().len()).unwrap();
    assert!(copied.paragraphs()[0].original);
    let mut b = RichBody::from_plain("Mine");
    b.select(4, 4).unwrap();
    b.paste(&copied).unwrap();
    assert_eq!(shown(&b), "MineHeading|From: Kit|Words|");
    // Into the owner's text above the original it was copied from.
    let mut b = body();
    b.select(2, 2).unwrap();
    b.paste(&copied).unwrap();
    assert_eq!(shown(&b), "HiHeading|From: Kit|Words||Bye||>Heading|>From: Kit|>Words|");
    // As a signature, whose text a mailbox file holds.
    let mut t = RichText::from_plain("Mine");
    t.put_signature(&copied, 4).unwrap();
    assert!(t.paragraphs().iter().all(|p| !p.original));
}

/// A change of the whole text (a plain editor's, `compose.set`) moves the mark as the same edits do.
#[test]
fn a_change_of_the_whole_text_keeps_the_mark_where_the_original_is() {
    for (now, marks) in [
        ("Hi\nmore\nBye\n\nHeading\nFrom: Kit\nWords\n", "Hi|more|Bye||>Heading|>From: Kit|>Words|"),
        ("Hi\nBye\n\nHeading\nFrom: Bo\nWords\n", "Hi|Bye||>Heading|>From: Bo|>Words|"),
        ("Hi\nBye\n\nTop\nFrom Bo\nWords\n", "Hi|Bye||>Top|>From Bo|>Words|"),
        ("Hi\nByeHeading\nFrom: Kit\nWords\n", "Hi|>ByeHeading|>From: Kit|>Words|"),
        ("Hi\nBye\n\none\ntwo\nthree\nHeading\nFrom: Kit\nWords\n", "Hi|Bye||one|two|three|>Heading|>From: Kit|>Words|"),
        ("Hi\nBye\n\nHeading\nFrom: Kit\nWords\nPS\n", "Hi|Bye||>Heading|>From: Kit|>Words|PS|"),
        ("Hi\nBye", "Hi|Bye"),
        // More than one place changed at once.
        ("One\ntwo\nBye\n\nHeading\nFrom: Bo\nWords\n", "One|two|Bye||>Heading|>From: Bo|>Words|"),
        ("One\nBye\n\nTop\nFrom: Kit\nWords\n", "One|Bye||>Top|>From: Kit|>Words|"),
        ("One\nHeading\nmine\n\nHeading\nFrom: Kit\nLast\n", "One|Heading|mine||>Heading|>From: Kit|>Last|"),
        ("One\nHeading\nFrom: Kit", "One|>Heading|>From: Kit"),
        ("Mine\nalone", "Mine|alone"),
    ] {
        let mut b = body();
        b.set_plain(now).unwrap();
        assert_eq!(shown(&b), marks, "{now:?}");
        assert!(b.undo());
        assert_eq!(shown(&b), START);
    }
}

/// The owner's text below the original stays theirs when both ends of the text change at once.
#[test]
fn a_change_round_the_original_leaves_the_text_below_it_the_owners() {
    let mut b = body();
    b.set_plain("Hi\nBye\n\nHeading\nFrom: Kit\nWords\nPS mine\n").unwrap();
    assert_eq!(shown(&b), "Hi|Bye||>Heading|>From: Kit|>Words|PS mine|");
    for (now, marks) in [
        ("Hello\nBye\n\nHeading\nFrom: Kit\nWords\nPS edited\n", "Hello|Bye||>Heading|>From: Kit|>Words|PS edited|"),
        ("Hello\nBye\n\nHeading\nFrom: Kit\nmore\nWords\nPS edited", "Hello|Bye||>Heading|>From: Kit|>more|>Words|PS edited"),
        // The end of the owner's line below it stays as it was, and so does all of it.
        ("Hello\nBye\n\nHeading\nFrom: Kit\nWords\nmine\n", "Hello|Bye||>Heading|>From: Kit|>Words|mine|"),
        ("Hello\nBye\n\nHeading\nFrom: Bo\nWords\nPS mine\n", "Hello|Bye||>Heading|>From: Bo|>Words|PS mine|"),
        ("Hello\nBye\n\nHeading\nFrom: Kit\nWords\n\n", "Hello|Bye||>Heading|>From: Kit|>Words||"),
        // Its last line is looked for below its start only, and never in half a line.
        ("Words\nBye\n\nHeading\nFrom: Kit\nChanged\nPS edited", "Words|Bye||>Heading|>From: Kit|>Changed|PS edited"),
        ("Hello\nBye\n\nHeading\nFrom: Kit\nChanged\nWordsmine\n", "Hello|Bye||>Heading|>From: Kit|>Changed|Wordsmine|"),
    ] {
        b.set_plain(now).unwrap();
        assert_eq!(shown(&b), marks, "{now:?}");
        assert!(b.undo());
    }
}

#[test]
fn the_mark_is_stored_only_where_it_is() {
    let json = serde_json::to_value(body().text()).unwrap();
    assert_eq!(json.to_string().matches("original").count(), 3);
    assert_eq!(serde_json::from_value::<RichText>(json).unwrap(), *body().text());
}
