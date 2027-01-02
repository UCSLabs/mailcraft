// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's autocorrect list: what is kept, and what a word just typed becomes.

use proptest::prelude::*;

use super::auto_correct::*;

fn list(pairs: &[(&str, &str)]) -> List {
    let mut list = List::empty();
    for (replace, with) in pairs {
        assert_eq!(list.set(replace, with), Ok(Set::Added), "{replace}");
    }
    list
}

/// The whole of `before` as it is after the word at its end is ended, all of it typed just now.
fn becomes(list: &List, before: &str) -> String {
    let Some(c) = list.correction(before, false, before.chars().count(), "en") else { return before.to_string() };
    let kept: String = before.chars().take(before.chars().count() - c.chars).collect();
    kept + &c.with
}

/// The owner's own entries.
fn own(list: &List) -> Vec<(&str, &str)> {
    list.iter().filter(|e| !e.starter).map(|e| (e.replace.as_str(), e.with.as_str())).collect()
}

/// `list` as the next run reads it.
fn kept(list: &List) -> List {
    serde_json::from_str(&serde_json::to_string(list).unwrap()).unwrap()
}

#[test]
fn what_there_is_to_start_with() {
    let l = List::default();
    assert_eq!(l.len(), STARTER.len(), "every one is fit to be kept, once");
    assert!(l.is_untouched() && l.iter().all(|e| e.starter));
    assert_eq!(serde_json::to_string(&l).unwrap(), "[]", "nothing of the owner's");
    for (replace, with) in STARTER {
        assert!(replace.chars().all(|c| c.is_ascii_lowercase()), "{replace}");
        assert!(List::default().get(with).is_none(), "{with} is itself replaced");
        assert_eq!(becomes(&l, replace), *with);
    }
    assert_eq!(becomes(&l, "Teh"), "The");
    assert_eq!(becomes(&l, "TEH"), "THE");
}

#[test]
fn what_there_is_to_start_with_is_for_english_alone() {
    let mut l = List::default();
    let teh = |l: &List, language: &str| l.correction("teh", false, 3, language).is_some();
    for (language, is) in [("en", true), ("en-GB", true), ("EN_us", true), ("en-US-x-builtin", true), ("de-DE", false), ("eng", false), ("", false)] {
        assert_eq!(teh(&l, language), is, "{language}");
    }
    // The owner's own is for any language: also the same pair, once they put it in themselves.
    assert_eq!(l.set("teh", "the"), Ok(Set::Changed));
    assert_eq!(l.set("teh", "the"), Ok(Set::Unchanged));
    assert!(teh(&l, "de-DE") && teh(&kept(&l), "de-DE"));
    // One of the owner's for the same letters in capitals doesn't bring in the other.
    let mut l = List::default();
    l.set("TEH", "Tehran").unwrap();
    assert_eq!(l.correction("Teh", false, 3, "de"), None);
    assert_eq!(l.correction("TEH", false, 3, "de").unwrap().with, "Tehran");
}

#[test]
fn one_removed_or_changed_never_comes_back() {
    let mut l = List::default();
    assert!(l.remove("teh"));
    assert_eq!(l.set("waht", "what?"), Ok(Set::Changed));
    assert!(!l.is_untouched());
    let mut l = kept(&l);
    assert!(l.get("teh").is_none());
    assert_eq!(own(&l), [("waht", "what?")]);
    assert_eq!(l.len(), STARTER.len() - 1);
    // Their own in its place, removed again: nothing.
    assert!(l.remove("waht"));
    assert_eq!(l.set("teh", "ten"), Ok(Set::Added));
    assert!(l.remove("teh"));
    let l = kept(&l);
    assert!(l.get("teh").is_none() && l.get("waht").is_none());
    assert_eq!(kept(&l), l);
    // One that a later version had, removed there, is kept in mind by this one.
    let text = r#"[{"replace":"xyzzyx"}]"#;
    let later: List = serde_json::from_str(text).unwrap();
    assert_eq!(serde_json::to_string(&later).unwrap(), text);
}

#[test]
fn a_file_from_another_computer_leaves_the_starting_list_as_it_is() {
    let mut there = List::default();
    there.set("omw", "on my way").unwrap();
    there.remove("waht");
    let mut here = List::default();
    here.remove("teh");
    assert_eq!(here.add_text(&there.to_text()), Added { added: 2, unchanged: STARTER.len() - 2, ..Default::default() });
    assert_eq!(own(&here), [("omw", "on my way")]);
    assert!(here.get("teh").unwrap().starter && here.get("waht").unwrap().starter);
    // What the owner has for the same text gives way to the file, their own pair stays theirs.
    here.set("teh", "ten").unwrap();
    here.set("jsut", "just").unwrap();
    assert_eq!(here.add_text("teh\tthe\njsut\tjust\n"), Added { changed: 1, unchanged: 1, ..Default::default() });
    assert!(here.get("teh").unwrap().starter && !here.get("jsut").unwrap().starter);
}

/// What another version removed fills no room that taking out of this one's list needs.
#[test]
fn a_removal_stays_however_many_unknown_ones_there_are() {
    let lines: Vec<String> = (0..MAX_ENTRIES + 5).map(|n| format!(r#"{{"replace": "a{n}"}}"#)).collect();
    let mut l: List = serde_json::from_str(&format!("[{}]", lines.join(","))).unwrap();
    assert!(l.remove("teh"));
    let text = serde_json::to_string(&l).unwrap();
    assert!(!text.contains(&format!("\"a{MAX_ENTRIES}\"")), "bounded all the same");
    let back: List = serde_json::from_str(&text).unwrap();
    assert!(back.get("teh").is_none() && back.get("jsut").is_some());
}

#[test]
fn what_another_run_did_is_joined() {
    let mut l = List::default();
    l.set("omw", "on my way").unwrap();
    l.set("teh", "ten").unwrap();
    let mut newer = List::default();
    newer.set("omw", "on my watch").unwrap();
    newer.remove("teh");
    newer.remove("waht");
    l.join(&newer);
    assert_eq!(own(&l), [("omw", "on my watch")]);
    assert!(l.get("teh").is_none() && l.get("waht").is_none());
    let before = l.clone();
    l.join(&List::default());
    assert_eq!(l, before);
}

#[test]
fn an_entry_is_added_changed_and_removed() {
    let mut l = List::empty();
    assert_eq!(l.set(" teh ", " the "), Ok(Set::Added));
    assert_eq!(l.set("teh", "the"), Ok(Set::Unchanged));
    assert_eq!(l.set("teh", "ten"), Ok(Set::Changed));
    assert_eq!(l.get("teh").map(|e| e.with.as_str()), Some("ten"));
    assert_eq!(l.set("adn", "and"), Ok(Set::Added));
    assert_eq!(l.iter().map(|e| e.replace.as_str()).collect::<Vec<_>>(), ["adn", "teh"], "in order");
    assert!(!l.remove("Teh"), "another text");
    assert!(l.remove("teh"));
    assert!(!l.remove("teh"));
    assert_eq!(l.len(), 1);
}

#[test]
fn only_pairs_fit_to_be_kept_are() {
    let mut l = List::empty();
    for replace in ["", " ", ":)", "teh.", "-x", "a\tb", "a\nb", "a\u{2028}b", &"x".repeat(MAX_REPLACE + 1)] {
        assert_eq!(l.set(replace, "y"), Err(Refused::Replace), "{replace:?}");
    }
    for with in ["", "  ", "a\nb", "a\u{fffc}b", "a\u{0}b", &"x".repeat(MAX_WITH + 1)] {
        assert_eq!(l.set("teh", with), Err(Refused::With), "{with:?}");
    }
    assert_eq!(l.set("teh", "teh"), Err(Refused::Same));
    assert!(l.is_empty());
    for (replace, with) in [("dont", "don't"), ("w/e", "whatever"), ("e.g", "for example"), ("on teh way", "on the way"), ("tm", "\u{2122}")] {
        assert_eq!(l.set(replace, with), Ok(Set::Added), "{replace}");
    }
}

#[test]
fn a_full_list_takes_no_more_but_changes() {
    let mut l = List::empty();
    for i in 0..MAX_ENTRIES {
        l.set(&format!("a{i}"), "b").unwrap();
    }
    assert_eq!(l.set("teh", "the"), Err(Refused::Full));
    assert_eq!(l.set("a7", "c"), Ok(Set::Changed));
    assert_eq!(l.len(), MAX_ENTRIES);
}

#[test]
fn a_whole_word_is_replaced_and_no_part_of_one() {
    let l = list(&[("teh", "the")]);
    assert_eq!(becomes(&l, "teh"), "the");
    assert_eq!(becomes(&l, "on teh"), "on the");
    assert_eq!(becomes(&l, "(teh"), "(the");
    assert_eq!(becomes(&l, "\u{201c}teh"), "\u{201c}the");
    assert_eq!(becomes(&l, "'teh"), "'the");
    assert_eq!(becomes(&l, "one,teh"), "one,the");
    assert_eq!(becomes(&l, "\u{200f}teh"), "\u{200f}the");
    for left in ["lateh", "tehs", "well-teh", "teh-well", "teh's", "x_teh", "3teh", "#teh", "x=teh", "end.teh", "t eh"] {
        assert_eq!(becomes(&l, left), left);
    }
}

#[test]
fn apostrophes_hyphens_and_spaces_are_part_of_an_entry() {
    let l = list(&[("dont", "don't"), ("does'nt", "doesn't"), ("e-mial", "e-mail"), ("in teh", "in the"), ("teh", "THE")]);
    assert_eq!(becomes(&l, "I dont"), "I don't");
    assert_eq!(becomes(&l, "it does'nt"), "it doesn't");
    assert_eq!(becomes(&l, "it does\u{2019}nt"), "it doesn't", "either apostrophe");
    assert_eq!(becomes(&l, "an e-mial"), "an e-mail");
    assert_eq!(becomes(&l, "put in teh"), "put in the", "the longest wins");
    assert_eq!(becomes(&l, "put in\u{a0}teh"), "put in the");
    assert_eq!(becomes(&l, "begin teh"), "begin THE", "whole words for the first of several too");
}

#[test]
fn capitals_follow_what_was_typed() {
    let l = list(&[("teh", "the"), ("omw", "on my way"), ("i", "I"), ("br", "Best regards"), ("in teh", "in the")]);
    assert_eq!(becomes(&l, "Teh"), "The");
    assert_eq!(becomes(&l, "TEH"), "THE");
    assert_eq!(becomes(&l, "tEh"), "the");
    assert_eq!(becomes(&l, "Omw"), "On my way");
    assert_eq!(becomes(&l, "OMW"), "on my way", "an abbreviation");
    assert_eq!(becomes(&l, "BR"), "Best regards");
    assert_eq!(becomes(&l, "IN TEH"), "IN THE");
    assert_eq!(becomes(&l, "i"), "I");
    assert_eq!(becomes(&l, "I"), "I");
}

#[test]
fn an_entry_with_a_capital_is_for_text_typed_just_so() {
    let mut l = list(&[("US", "United States")]);
    assert_eq!(becomes(&l, "US"), "United States");
    assert_eq!(becomes(&l, "us"), "us");
    assert_eq!(becomes(&l, "Us"), "Us");
    l.set("us", "you and me").unwrap();
    assert_eq!(becomes(&l, "US"), "United States");
    assert_eq!(becomes(&l, "Us"), "You and me");
}

#[test]
fn what_is_right_already_is_left_whole() {
    let l = list(&[("new york", "New York"), ("york", "Yorkshire")]);
    assert_eq!(becomes(&l, "New York"), "New York");
    assert_eq!(becomes(&l, "new york"), "New York");
}

#[test]
fn turkish_capitals() {
    let l = list(&[("istabul", "istanbul")]);
    let with = |language| l.correction("Istabul", false, 7, language).map(|c| c.with);
    assert_eq!(with("tr-TR").as_deref(), Some("\u{130}stanbul"));
    assert_eq!(with("en").as_deref(), Some("Istanbul"));
    let dotted = |word: &str, language| l.correction(word, false, 9, language).map(|c| (c.chars, c.with));
    assert_eq!(dotted("\u{130}stabul", "tr-TR"), Some((7, "\u{130}stanbul".to_string())));
    assert_eq!(dotted("a \u{130}STABUL", "tr-TR"), Some((7, "\u{130}STANBUL".to_string())));
    // One written with it in the list is for that alone.
    let l = list(&[("\u{130}st", "\u{130}stanbul"), ("ist", "Istria")]);
    assert_eq!((becomes(&l, "\u{130}st"), becomes(&l, "ist")), ("\u{130}stanbul".into(), "Istria".into()));
}

#[test]
fn right_to_left_text() {
    // Hebrew and Arabic words, with their own punctuation ending them.
    let l = list(&[("\u{5e9}\u{5dc}\u{5d5}", "\u{5e9}\u{5dc}\u{5d5}\u{5dd}"), ("\u{645}\u{631}", "\u{645}\u{631}\u{62d}\u{628}\u{627}")]);
    assert_eq!(becomes(&l, "\u{5e9}\u{5dc}\u{5d5}"), "\u{5e9}\u{5dc}\u{5d5}\u{5dd}");
    assert_eq!(becomes(&l, "a \u{645}\u{631}"), "a \u{645}\u{631}\u{62d}\u{628}\u{627}");
    assert!(ends_word('\u{60c}') && ends_word('\u{61f}') && !ends_word('\u{5be}'));
}

#[test]
fn never_in_an_address_or_a_path() {
    let l = list(&[("teh", "the")]);
    for left in [
        "https://example.org/?teh",
        "https://example.org/a,teh",
        "www.example.org?teh",
        "alice@teh",
        "alice@example.org,teh",
        "C:\\files(teh",
        "a/b,teh",
        "example.org?teh",
    ] {
        assert_eq!(becomes(&l, left), left);
    }
    assert_eq!(becomes(&l, "see https://example.org teh"), "see https://example.org the");
}

#[test]
fn only_what_was_typed_and_only_what_is_seen() {
    let l = list(&[("teh", "the"), ("in teh", "in the")]);
    assert_eq!(l.correction("in teh", false, 2, "en"), None, "half of it was there before");
    assert_eq!(l.correction("in teh", false, 3, "en").map(|c| c.chars), Some(3));
    assert_eq!(l.correction("teh", true, 3, "en"), None, "what stands before it isn't seen");
    assert_eq!(l.correction("", false, 0, "en"), None);
}

#[test]
fn what_ends_a_word() {
    for c in " \t\n\u{2028}\u{a0},.;:!?\"()[]{}<>\u{2014}\u{2026}\u{201d}".chars() {
        assert!(ends_word(c), "{c:?}");
    }
    for c in "a1'\u{2019}-_@/\\&#=+*%$".chars() {
        assert!(!ends_word(c), "{c:?}");
    }
}

#[test]
fn text_put_in_at_once_is_taken_apart_where_keys_would_end_a_word() {
    assert_eq!(pieces("teh cat..\n"), ["teh", " ", "cat", ".", ".", "\n"]);
    assert_eq!(pieces("\u{4f60}\u{597d}\u{ff0c}teh"), ["\u{4f60}\u{597d}", "\u{ff0c}", "teh"]);
    assert_eq!(pieces("teh\r\n\r\ncat\r"), ["teh", "\r\n", "\r\n", "cat", "\r"], "one line end each");
    for whole in ["", "teh", " ", "\r\n"] {
        assert_eq!(pieces(whole), [whole]);
    }
    let long = "teh ".repeat(MAX_AT_ONCE);
    assert_eq!(pieces(&long), [long.as_str()]);
}

#[test]
fn a_text_file_goes_out_and_comes_back() {
    let l = list(&[("teh", "the"), ("in teh", "in the"), ("caf", "caf\u{e9}")]);
    let text = l.to_text();
    assert_eq!(text, "caf\tcaf\u{e9}\nin teh\tin the\nteh\tthe\n");
    let mut back = List::empty();
    assert_eq!(back.add_text(&text), Added { added: 3, ..Default::default() });
    assert_eq!(back.to_text(), text);
    let other = "\u{feff}teh\tten\r\n\r\nno tab here\r\n:)\tsmile\r\na\tb\tc\r\ncaf\tcaf\u{e9}\r\n";
    assert_eq!(back.add_text(other), Added { added: 0, changed: 1, unchanged: 1, left_out: 3, no_room: 0 });
    assert_eq!(back.get("teh").map(|e| e.with.as_str()), Some("ten"));
}

#[test]
fn a_settings_file_somebody_else_wrote() {
    let read = |text: &str| serde_json::from_str::<List>(text).unwrap();
    let l = read(r#"[{"replace":"teh","with":"the"},{"replace":"\n","with":"x"},{"replace":4},"x",null,{"replace":"teh","with":"ten"}]"#);
    assert_eq!(own(&l), [("teh", "ten")]);
    for other in ["null", "3", "{}", "\"teh\"", "[]", r#"[{"replace":"\n"},{"replace":""},{"replace":"teh","with":3}]"#] {
        assert_eq!(read(other), List::default(), "{other}");
    }
    let many: Vec<_> = (0..MAX_ENTRIES + 50).map(|i| Entry { replace: format!("a{i}"), with: "b".into(), starter: false }).collect();
    let l = read(&serde_json::to_string(&many).unwrap());
    assert_eq!((own(&l).len(), l.len()), (MAX_ENTRIES, MAX_ENTRIES + STARTER.len()), "what there is to start with takes no room");
    let gone: Vec<_> = (0..MAX_ENTRIES + 50).map(|i| format!(r#"{{"replace":"a{i}"}}"#)).collect();
    assert_eq!(serde_json::to_value(read(&format!("[{}]", gone.join(",")))).unwrap().as_array().unwrap().len(), MAX_ENTRIES);
    let l = list(&[("teh", "the")]);
    assert_eq!(serde_json::to_string(&l).unwrap(), r#"[{"replace":"teh","with":"the"}]"#);
}

#[test]
fn a_run_of_typing() {
    let run = Run::typed(None, 5, 1);
    assert_eq!((run.open(6), run.open(5)), (1, 0));
    let run = Run::typed(Some(run), 6, 2);
    assert_eq!(run.open(8), 3);
    assert_eq!(Run::typed(Some(run), 9, 1).open(10), 1, "elsewhere: another run");
    assert_eq!(run.erased(8).unwrap().open(7), 2);
    assert_eq!(run.erased(7), None);
    let done = run.replaced(9, 10, '.');
    assert_eq!(done.open(10), 1);
    assert!(done.takes_back('c') && done.takes_back('/') && !done.takes_back(' ') && !done.takes_back('.'));
    assert!(!run.replaced(9, 10, ',').takes_back('c'));
    let quoted = run.replaced(9, 10, '"');
    assert!(quoted.takes_back('@') && !quoted.takes_back('c') && !quoted.takes_back(' '));
    assert_eq!(done.erased(10).unwrap().open(9), 0, "the replacement isn't replaced");
    assert_eq!(done.erased(10).unwrap().erased(9).unwrap().open(8), 3, "a change to it is");
}

proptest! {
    #[test]
    fn any_text_is_taken_or_refused(replace in "\\PC{0,80}", with in "\\PC{0,40}", before in "\\PC{0,400}", typed in 0usize..500, cut: bool) {
        let mut l = list(&[("teh", "the")]);
        let _ = l.set(&replace, &with);
        let chars = before.chars().count();
        if let Some(c) = l.correction(&before, cut, typed, "en") {
            prop_assert!(c.chars > 0 && c.chars <= chars.min(typed) && c.with.chars().count() <= MAX_WITH);
        }
        let exact = l.correction(&replace, false, usize::MAX, "en");
        prop_assert!(exact.is_none_or(|c| c.chars <= replace.chars().count()));
    }

    #[test]
    fn any_file_is_read(text in "(?s).{0,600}") {
        let mut l = List::empty();
        let done = l.add_text(&text);
        prop_assert_eq!(l.len(), done.added);
        let mut back = List::empty();
        back.add_text(&l.to_text());
        prop_assert_eq!(back, l);
    }
}
