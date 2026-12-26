// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Categories as the keywords of an IMAP server.

use proptest::prelude::*;

use crate::Message;
use crate::keywords::*;

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|w| w.to_string()).collect()
}

/// A message with the categories `here`, whose server last said `there`.
fn message(here: &[&str], there: &[&str]) -> Message {
    Message { categories: words(here), keywords: ServerKeywords { words: words(there), ..Default::default() }, ..Default::default() }
}

fn unlisted(_: &str) -> Option<String> {
    None
}

#[test]
fn a_name_is_written_as_a_keyword_and_read_back() {
    for (name, word) in [
        ("Work", "Work"),
        ("Project Red", "Project&20Red"),
        ("Caf\u{e9}", "Caf&c3&a9"),
        ("R&D", "R&26D"),
        ("$Work", "&24Work"),
        ("US$", "US$"),
        ("(a) {b} [c] %d *e \"f\" g\\h", "&28a&29&20&7bb}&20[c&5d&20&25d&20&2ae&20&22f&22&20g&5ch"),
        ("To-do, a/b; c:d", "To-do,&20a/b;&20c:d"),
    ] {
        assert_eq!(keyword_of(name).as_deref(), Some(word), "{name}");
        assert_eq!(category_of(word).as_deref(), Some(name), "{word}");
    }
}

#[test]
fn a_name_that_means_something_else_or_is_too_long_has_no_keyword() {
    for name in ["", "Junk", "NonJunk", "NOTJUNK", "Forwarded", "mdnsent"] {
        assert_eq!(keyword_of(name), None, "{name}");
    }
    assert!(keyword_of(&"a".repeat(MAX_KEYWORD)).is_some());
    assert_eq!(keyword_of(&"a".repeat(MAX_KEYWORD + 1)), None);
    assert_eq!(keyword_of(&"\u{e9}".repeat(22)), None, "132 bytes written out");
}

#[test]
fn a_keyword_with_a_meaning_of_its_own_is_no_category() {
    for word in ["", "\\Seen", "\\*", "$Junk", "$MDNSent", "$Forwarded", "$label1", "junk", "NonJunk", "two words", "a)", "a\"b", "a\r\nb", "\u{e9}"]
    {
        assert_eq!(category_of(word), None, "{word:?}");
    }
    assert_eq!(category_of(&"a".repeat(MAX_KEYWORD + 1)), None);
    // An escape can't bring back a line break, nor what shows nothing at all.
    assert_eq!(category_of("a&0d&0ab").as_deref(), Some("a  b"));
    assert_eq!(category_of("&20&0a"), None);
}

#[test]
fn a_keyword_not_written_as_ours_is_shown_as_it_is() {
    for word in ["R&D", "a&", "a&2", "a&zz", "a&ff", "&+a"] {
        assert_eq!(category_of(word).as_deref(), Some(word));
    }
}

#[test]
fn only_the_difference_goes_up() {
    let m = message(&["Work", "Project Red"], &["work", "old", "$forwarded"]);
    assert_eq!(changes(&m, |_| true), (words(&["Project&20Red"]), words(&["old", "$forwarded"])));
    // Not a name the message came with, which isn't on the list.
    assert_eq!(changes(&m, |name| name == "Work").0, words(&[]));
    let m = Message { forwarded: true, ..message(&[], &[]) };
    assert_eq!(changes(&m, |_| false), (words(&["$Forwarded"]), words(&[])));
    assert_eq!(changes(&message(&["R&D"], &["R&D"]), |_| true), Default::default(), "however the server writes it");
}

#[test]
fn what_the_server_does_not_keep_stays_here_until_the_owner_changes_it() {
    let mut m = message(&["Work"], &[]);
    m.keywords.took(&[], &[], &words(&["Work"]));
    assert_eq!(changes(&m, |_| true), Default::default());
    take_in(&mut m, &[], false, unlisted);
    assert_eq!((m.categories.clone(), changes(&m, |_| true)), (words(&["Work"]), Default::default()), "a listing without it takes nothing off");
    m.keywords.ask_again("WORK");
    assert_eq!(changes(&m, |_| true).0, words(&["Work"]));
}

#[test]
fn what_changed_there_comes_down_and_what_changed_here_stays() {
    // Here: Red added, Blue taken off. There: Green added, Old taken off.
    let mut m = message(&["Same", "Old", "Red"], &["same", "old", "blue"]);
    let seen = take_in(&mut m, &words(&["same", "blue", "green"]), false, |name| (name == "green").then(|| "Green".to_string()));
    assert!(seen);
    assert_eq!(m.categories, words(&["Same", "Red", "Green"]));
    assert_eq!(changes(&m, |_| true), (words(&["Red"]), words(&["blue"])));
    // The same again says nothing new, in any letter case.
    assert!(as_known(&m, &words(&["GREEN", "Same", "Blue"])));
    assert!(!take_in(&mut m, &words(&["SAME", "blue", "green"]), false, unlisted));
}

#[test]
fn the_forwarded_mark_goes_both_ways() {
    let mut m = message(&[], &[]);
    assert!(take_in(&mut m, &words(&["$forwarded"]), false, unlisted));
    assert!(m.forwarded && changes(&m, |_| true) == Default::default());
    assert!(take_in(&mut m, &[], false, unlisted));
    assert!(!m.forwarded);
    m.forwarded = true;
    assert!(!take_in(&mut m, &[], false, unlisted), "marked here: it waits");
    assert_eq!(changes(&m, |_| true).0, words(&["$Forwarded"]));
}

#[test]
fn a_list_cut_short_takes_nothing_off() {
    let mut m = message(&["Work"], &["work"]);
    take_in(&mut m, &words(&["red"]), true, unlisted);
    assert_eq!(m.categories, words(&["Work", "red"]));
    assert_eq!(changes(&m, |_| true), Default::default());
}

#[test]
fn a_keyword_lost_in_a_move_goes_up_again() {
    let mut m = message(&["Work"], &["work", "old"]);
    m.keywords.moved = true;
    take_in(&mut m, &words(&["old"]), false, unlisted);
    assert_eq!(m.categories, words(&["Work"]));
    assert_eq!(changes(&m, |_| true), (words(&["Work"]), words(&["old"])), "and one taken off meanwhile still goes");
    take_in(&mut m, &words(&["work"]), false, unlisted);
    take_in(&mut m, &[], false, unlisted);
    assert!(m.categories.is_empty(), "from then on, one gone there goes here");
}

#[test]
fn categories_a_message_came_with_are_not_sent() {
    let mut m = message(&["Sale", "Work"], &[]);
    arrived(&mut m, &words(&["work", "red"]), unlisted);
    assert_eq!(m.categories, words(&["Sale", "Work", "red"]));
    assert_eq!(changes(&m, |_| true), Default::default());
}

#[test]
fn flags_that_say_nothing_are_left_out() {
    let flags = words(&["\\Seen", "$MDNSent", "Work", "WORK", "$Forwarded", "NonJunk", "a&20b"]);
    assert_eq!(known(&flags), words(&["Work", "$Forwarded", "a&20b"]));
    let many: Vec<String> = (0..500).map(|n| format!("k{n}")).collect();
    assert_eq!(known(&many).len(), MAX_KEYWORDS);
}

#[test]
fn a_file_with_anything_in_it_is_tidied() {
    let mut k =
        ServerKeywords { words: vec!["x\r\nA1 LOGOUT".into(), "ok".into(), "y".repeat(10_000)], kept_here: vec!["a b".into(); 100], moved: false };
    k.words.extend((0..500).map(|n| format!("k{n}")));
    k.tidy();
    assert_eq!((k.words.len(), k.words[0].as_str(), k.kept_here.len()), (MAX_KEYWORDS, "ok", 0));
}

proptest! {
    /// Any name reads back as it was, and what is sent is one word that ends no list or line.
    #[test]
    fn any_name_survives_the_round(name in "\\PC{0,60}") {
        if let Some(word) = keyword_of(&name) {
            let fits = word.len() <= MAX_KEYWORD && word.bytes().all(|b| b.is_ascii_graphic() && !b"(){%*\"\\]".contains(&b));
            prop_assert!(fits, "a keyword as the protocol has them");
            prop_assert_eq!(category_of(&word), crate::remote::category_name(&name));
            let lower = category_of(&word.to_ascii_lowercase());
            prop_assert_eq!(lower.map(|n| n.to_ascii_lowercase()), category_of(&word).map(|n| n.to_ascii_lowercase()));
        }
    }

    /// Whatever a server lists, twice, the message settles: nothing is left to send.
    #[test]
    fn whatever_a_server_says_settles(a in prop::collection::vec("[ -~]{0,12}|&[0-9a-f]{2}|\\PC{0,6}", 0..80), b in prop::collection::vec("[ -~]{0,12}", 0..80)) {
        let mut m = Message::default();
        for list in [&a, &b, &a] {
            take_in(&mut m, &known(list), false, unlisted);
            prop_assert_eq!(changes(&m, |_| true), Default::default());
        }
    }
}
