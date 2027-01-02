// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The words of a signature stay known as its own when they come to stand in a paragraph that
//! isn't the signature's ([`Run::signature`]), as grammar checking asks (#954).

use super::*;

fn signed() -> RichText {
    let mut t = RichText::from_plain("Hi there");
    t.put_signature(&RichText::from_plain("Avery\nLumen"), 8).unwrap();
    assert_eq!(t.to_plain(), "Hi there\nAvery\nLumen");
    t
}

/// The words known as the signature's outside its paragraphs.
fn joined(t: &RichText) -> String {
    t.paragraphs().iter().filter(|p| !p.signature).flat_map(|p| &p.runs).filter(|run| run.signature).map(|run| run.text.as_str()).collect()
}

/// All that is known as the signature's.
fn known(t: &RichText) -> String {
    t.paragraphs().iter().flat_map(|p| p.runs.iter().filter(|run| p.signature || run.signature)).map(|run| run.text.as_str()).collect()
}

#[test]
fn deleting_the_break_before_it_keeps_its_words_known() {
    let mut t = signed();
    assert_eq!(joined(&t), "");
    t.delete(8, 9).unwrap();
    assert_eq!((t.to_plain().as_str(), joined(&t).as_str(), known(&t).as_str()), ("Hi thereAvery\nLumen", "Avery", "AveryLumen"));
    // Words typed before them, or among them, are the owner's.
    t.insert(8, ", ", &Style::default()).unwrap();
    t.insert(12, "-", &Style::default()).unwrap();
    assert_eq!((t.to_plain().as_str(), joined(&t).as_str()), ("Hi there, Av-ery\nLumen", "Avery"));
    // Deleted, nothing of them is left.
    t.delete(10, t.len()).unwrap();
    assert_eq!((t.to_plain().as_str(), known(&t).as_str()), ("Hi there, ", ""));
}

#[test]
fn a_selection_from_the_owners_words_into_it_keeps_the_rest_known() {
    let mut t = signed();
    t.delete(2, 11).unwrap();
    assert_eq!((t.to_plain().as_str(), known(&t).as_str()), ("Hiery\nLumen", "eryLumen"));
}

#[test]
fn a_line_put_in_before_it_keeps_its_words_known_also_once_that_line_goes() {
    let mut t = signed();
    t.insert(9, "\n", &Style::default()).unwrap();
    assert_eq!((t.to_plain().as_str(), known(&t).as_str()), ("Hi there\n\nAvery\nLumen", "AveryLumen"));
    t.delete(8, 10).unwrap();
    assert_eq!((t.to_plain().as_str(), known(&t).as_str()), ("Hi thereAvery\nLumen", "AveryLumen"));
}

#[test]
fn every_change_of_the_text_keeps_them_known() {
    let mut t = signed();
    t.delete(8, 9).unwrap();
    let json = serde_json::to_string(&t).unwrap();
    assert_eq!(serde_json::from_str::<RichText>(&json).unwrap(), t, "kept with a message being written");
    t.format(9, 11, &Format::Bold(true)).unwrap();
    assert_eq!(known(&t), "AveryLumen");
    let part = t.slice(6, t.len()).unwrap();
    assert_eq!(known(&part), "AveryLumen");
    let mut b = RichBody::new(signed());
    b.delete(8, 9).unwrap();
    assert_eq!(joined(b.text()), "Avery");
    assert!(b.undo());
    assert_eq!((joined(b.text()).as_str(), b.text().signature().map(|s| s.to_plain())), ("", Some("Avery\nLumen".into())));
    assert!(b.redo());
    assert_eq!(joined(b.text()), "Avery");
}

#[test]
fn a_signature_nothing_was_done_to_is_marked_as_before() {
    let t = signed();
    assert!(t.paragraphs().iter().flat_map(|p| &p.runs).all(|run| !run.signature));
    assert!(!serde_json::to_string(&t.signature().unwrap()).unwrap().contains("signature"));
}
