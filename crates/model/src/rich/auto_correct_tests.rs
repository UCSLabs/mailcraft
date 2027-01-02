// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Autocorrect in a message being written: typed as the keyboard types, a character at a time.

use super::*;
use crate::auto_correct::List;

fn list(pairs: &[(&str, &str)]) -> List {
    let mut list = List::empty();
    for (replace, with) in pairs {
        list.set(replace, with).unwrap();
    }
    list
}

fn teh() -> List {
    list(&[("teh", "the"), ("adn", "and"), ("omw", "on my way"), ("in teh", "in the")])
}

fn keys(b: &mut RichBody, list: &List, text: &str) {
    keys_with(b, list, text, None);
}

/// Type `text`; `capitals`: with sentence capitals on too, sent as the editor does.
fn keys_with(b: &mut RichBody, list: &List, text: &str, capitals: Option<&str>) {
    for c in text.chars() {
        let key = c.to_string();
        let correction = b.correction(&key, list, "en").map(|(_, c)| c);
        b.type_as_keyed(&key, &AsTyped { correction, capitals: capitals.filter(|_| c.is_whitespace()) }).unwrap();
    }
}

fn typed(text: &str) -> RichBody {
    let mut b = RichBody::default();
    keys(&mut b, &teh(), text);
    b
}

#[test]
fn a_word_is_replaced_when_it_is_ended() {
    assert_eq!(typed("teh").plain(), "teh", "not ended yet");
    for end in [" ", ",", ".", "!", "?", ")", "\n", "\t", "\u{2028}", ":", "\u{2026}"] {
        let b = typed(&format!("see teh{end}"));
        assert_eq!(b.text().text(), format!("see the{end}"));
        assert_eq!(b.selection(), Selection::caret(8), "after what ended it");
    }
    assert_eq!(typed("Teh cat adn teh dog, omw.").plain(), "The cat and the dog, on my way.");
    assert_eq!(typed("one\nin teh\ntwo").plain(), "one\nin the\ntwo");
}

#[test]
fn an_empty_list_changes_nothing() {
    let (mut with, mut without) = (RichBody::default(), RichBody::default());
    keys(&mut with, &List::empty(), "teh cat. teh\n");
    for c in "teh cat. teh\n".chars() {
        without.type_text(&c.to_string()).unwrap();
    }
    assert_eq!((with.text(), with.undo_len()), (without.text(), without.undo_len()));
}

#[test]
fn the_list_to_start_with_is_for_english() {
    let written = |language: &str| {
        let mut b = RichBody::default();
        for c in "teh cat ".chars() {
            let correction = b.correction(&c.to_string(), &List::default(), language).map(|(_, c)| c);
            b.type_as_keyed(&c.to_string(), &AsTyped { correction, capitals: None }).unwrap();
        }
        (b.plain(), b.undo_len())
    };
    assert_eq!(written("en-GB").0, "the cat ");
    let mut without = RichBody::default();
    for c in "teh cat ".chars() {
        without.type_text(&c.to_string()).unwrap();
    }
    assert_eq!(written("nl"), ("teh cat ".to_string(), without.undo_len()));
}

#[test]
fn undo_takes_back_the_replacement_alone() {
    let mut b = typed("see teh ");
    assert!(b.undo());
    assert_eq!((b.plain().as_str(), b.selection()), ("see teh ", Selection::caret(8)));
    // Not again, with what is typed next or the same key again.
    keys(&mut b, &teh(), "cat ");
    assert_eq!(b.plain(), "see teh cat ");
    let mut b = typed("see teh ");
    b.undo();
    b.backspace().unwrap();
    keys(&mut b, &teh(), " ");
    assert_eq!(b.plain(), "see teh ");
    let mut b = typed("see teh ");
    b.undo();
    assert!(b.redo());
    assert_eq!(b.plain(), "see the ");
    b.undo();
    b.undo();
    assert_eq!(b.plain(), "", "then what was typed, as one");
}

#[test]
fn what_went_in_is_not_replaced_in_turn() {
    let l = list(&[("a", "b"), ("b", "c")]);
    let mut b = RichBody::default();
    keys(&mut b, &l, "a ");
    b.backspace().unwrap();
    keys(&mut b, &l, " ");
    assert_eq!(b.plain(), "b ");
    // Changed by hand, it is typed text again.
    let mut b = typed("teh ");
    for _ in 0..4 {
        b.backspace().unwrap();
    }
    keys(&mut b, &teh(), "teh ");
    assert_eq!(b.plain(), "the ");
}

#[test]
fn an_address_is_left_alone() {
    for text in
        ["teh.example ", "www.teh.example ", "teh@example.org ", "alice@teh.example ", "https://teh.example/teh?teh ", "teh:8080 ", "teh.txt "]
    {
        assert_eq!(typed(text).plain(), text);
    }
    // As if it had never been replaced: one step of typing.
    let mut b = typed("teh.example");
    assert_eq!(b.undo_len(), 1);
    b.undo();
    assert_eq!(b.plain(), "");
    assert_eq!(typed("teh. teh: teh...").plain(), "the. the: the...");
}

#[test]
fn only_text_typed_just_now() {
    // There before, pasted, or put in by a command.
    let mut b = RichBody::from_plain("teh");
    b.select(3, 3).unwrap();
    keys(&mut b, &teh(), " ");
    assert_eq!(b.plain(), "teh ");
    let mut b = RichBody::default();
    b.paste(&RichText::from_plain("teh")).unwrap();
    keys(&mut b, &teh(), " ");
    assert_eq!(b.plain(), "teh ");
    let mut b = RichBody::default();
    b.type_text("teh").unwrap();
    keys(&mut b, &teh(), " ");
    b.type_text("teh ").unwrap();
    assert_eq!(b.plain(), "teh teh ");
    // Half of it.
    let mut b = RichBody::default();
    b.paste(&RichText::from_plain("te")).unwrap();
    keys(&mut b, &teh(), "h ");
    assert_eq!(b.plain(), "teh ");
    // The caret was moved away and back.
    let mut b = typed("teh");
    b.select(0, 0).unwrap();
    b.select(3, 3).unwrap();
    keys(&mut b, &teh(), " ");
    assert_eq!(b.plain(), "teh ");
}

#[test]
fn a_word_put_right_with_backspace_is_typed_text() {
    let mut b = typed("texh");
    b.backspace().unwrap();
    b.backspace().unwrap();
    keys(&mut b, &teh(), "h ");
    assert_eq!(b.plain(), "the ");
}

#[test]
fn the_look_stays() {
    let mut b = RichBody::default();
    keys(&mut b, &teh(), "see ");
    b.toggle_bold().unwrap();
    keys(&mut b, &teh(), "teh");
    b.toggle_bold().unwrap();
    keys(&mut b, &teh(), " cat");
    let runs = |b: &RichBody| b.text().paragraphs()[0].runs.iter().map(|r| (r.text.clone(), r.style.bold)).collect::<Vec<_>>();
    assert_eq!(runs(&b), [("see ".into(), false), ("the".into(), true), (" cat".into(), false)]);
    // In a link, nothing.
    let mut b = RichBody::default();
    keys(&mut b, &teh(), "te");
    b.select(0, 2).unwrap();
    b.set_link(Some("https://example.org/")).unwrap();
    b.select(2, 2).unwrap();
    keys(&mut b, &teh(), "h ");
    assert!(b.plain().starts_with("teh"));
}

#[test]
fn with_the_capital_of_a_sentence_it_is_one_step() {
    let mut b = RichBody::default();
    keys_with(&mut b, &teh(), "teh cat. omw ", Some("en"));
    assert_eq!(b.plain(), "The cat. On my way ");
    b.undo();
    assert_eq!(b.plain(), "The cat. omw ");
    // Ended by a comma, the capital comes with the space after it.
    let mut b = RichBody::default();
    keys_with(&mut b, &teh(), "teh, ", Some("en"));
    assert_eq!(b.plain(), "The, ");
}

#[test]
fn a_selection_typed_over_starts_anew() {
    let mut b = typed("one teh");
    b.select(4, 7).unwrap();
    keys(&mut b, &teh(), " ");
    assert_eq!(b.plain(), "one  ");
    let mut b = typed("one two");
    b.select(4, 7).unwrap();
    keys(&mut b, &teh(), "teh ");
    assert_eq!(b.plain(), "one the ");
}

#[test]
fn before_text_that_stands_there() {
    let mut b = RichBody::from_plain("a  b\nnext");
    b.select(2, 2).unwrap();
    keys(&mut b, &teh(), "omw,");
    assert_eq!((b.plain().as_str(), b.selection()), ("a on my way, b\nnext", Selection::caret(12)));
}

/// #2907: a key costs no more in a long message, beside what typing itself does.
#[test]
fn a_long_paragraph_is_looked_at_near_the_caret_alone() {
    let mut b = RichBody::from_plain(&"word ".repeat(20_000));
    b.select(100_000, 100_000).unwrap();
    keys(&mut b, &teh(), "teh ");
    assert!(b.plain().ends_with("word the "));
}

/// What stands after the caret already never comes as a key that takes a replacement back.
#[test]
fn an_address_whose_end_stands_there_is_left_alone() {
    let before = |rest: &str, typed: &str| {
        let mut b = RichBody::from_plain(rest);
        keys(&mut b, &teh(), typed);
        b.plain()
    };
    assert_eq!(before("example", "teh."), "teh.example");
    assert_eq!(before("//example.org", "teh:"), "teh://example.org");
    assert_eq!(before("example", "teh "), "the example");
    for rest in [" example", "", "\nexample", ") example"] {
        assert_eq!(before(rest, "teh."), format!("the.{rest}"));
    }
}
