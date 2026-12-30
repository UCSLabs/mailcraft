// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's record: two computers that change their lists apart and come together through one
//! file. The names are invented.

use proptest::prelude::*;

use super::*;
use crate::auto_correct::STARTER;

const YEAR: u64 = 366 * 24 * 3_600 * 1_000;
const T: u64 = 1_797_580_800_000;

/// One computer: its lists, its record and its clock.
#[derive(Clone)]
struct Pc {
    list: List,
    words: Vec<String>,
    record: OwnRecord,
    first: bool,
}

impl Pc {
    fn new() -> Pc {
        Pc { list: List::default(), words: Vec::new(), record: OwnRecord::default(), first: true }
    }

    fn noted(&mut self, now: u64) -> &mut Pc {
        self.record.note(&self.list, &self.words, now, std::mem::take(&mut self.first));
        self
    }

    fn set(&mut self, replace: &str, with: &str, now: u64) {
        self.list.set(replace, with).unwrap();
        self.noted(now);
    }

    fn remove(&mut self, replace: &str, now: u64) {
        assert!(self.list.remove(replace));
        self.noted(now);
    }

    fn word(&mut self, word: &str, now: u64) {
        self.words.push(word.into());
        self.noted(now);
    }

    fn unword(&mut self, word: &str, now: u64) {
        self.words.retain(|w| w != word);
        self.noted(now);
    }

    /// Read `file`, merge, write: what the file says then.
    fn sync(&mut self, file: &mut Vec<u8>, now: u64) {
        let both = self.record.merge(&OwnRecord::from_file(file).unwrap()).pruned(now);
        (self.list, self.words) = both.give(&self.list, &self.words);
        self.record = both.clone();
        assert!(!self.record.note(&self.list, &self.words, now, false), "what it gave is what it has");
        *file = both.to_file().unwrap();
    }

    fn with(&self, replace: &str) -> Option<&str> {
        self.list.get(replace).map(|e| e.with.as_str())
    }
}

#[test]
fn an_untouched_list_says_nothing() {
    let mut pc = Pc::new();
    pc.noted(T);
    assert!(pc.record.is_empty());
    assert_eq!(pc.record.to_file().unwrap(), br#"{"v":1}"#);
}

#[test]
fn the_file_is_as_the_documentation_says() {
    let mut pc = Pc::new();
    pc.noted(T);
    pc.set("hq", "Head Quarters", T + 1);
    pc.remove("teh", T + 2);
    pc.word("Vexillary", T + 3);
    pc.word("oldname", T + 4);
    pc.unword("oldname", T + 5);
    let file: Value = serde_json::from_slice(&pc.record.to_file().unwrap()).unwrap();
    assert_eq!(
        file,
        json!({"v": 1,
            "autoCorrect": [{"replace": "hq", "with": "Head Quarters", "at": T + 1}, {"replace": "teh", "starter": true, "at": T + 2}],
            "dictionary": [{"word": "Vexillary", "at": T + 3}, {"word": "oldname", "gone": true, "at": T + 5}]})
    );
    assert_eq!(OwnRecord::from_file(&pc.record.to_file().unwrap()).unwrap(), pc.record);
}

#[test]
fn two_computers_that_changed_different_things_have_both() {
    let (mut a, mut b, mut file) = (Pc::new(), Pc::new(), Vec::new());
    a.noted(T);
    b.noted(T);
    a.set("hq", "Head Quarters", T + 1);
    a.word("Vexillary", T + 1);
    b.set("asap", "as soon as possible", T + 2);
    b.remove("teh", T + 2);
    a.sync(&mut file, T + 3);
    b.sync(&mut file, T + 4);
    a.sync(&mut file, T + 5);
    for pc in [&a, &b] {
        assert_eq!((pc.with("hq"), pc.with("asap"), pc.with("teh")), (Some("Head Quarters"), Some("as soon as possible"), None));
        assert_eq!(pc.words, ["Vexillary"]);
    }
    assert_eq!(a.record, b.record);
}

#[test]
fn a_removal_wins_over_what_it_removed_and_does_not_come_back() {
    let (mut a, mut b, mut file) = (Pc::new(), Pc::new(), Vec::new());
    a.noted(T);
    a.set("hq", "Head Quarters", T + 1);
    a.word("Vexillary", T + 1);
    a.sync(&mut file, T + 2);
    b.noted(T);
    b.sync(&mut file, T + 3);
    assert_eq!(b.with("hq"), Some("Head Quarters"));
    // B was away while A removed both, and has them still when it comes back.
    a.remove("hq", T + 4);
    a.unword("Vexillary", T + 4);
    a.sync(&mut file, T + 5);
    b.sync(&mut file, T + 6);
    a.sync(&mut file, T + 7);
    assert_eq!((a.with("hq"), b.with("hq")), (None, None));
    assert!(a.words.is_empty() && b.words.is_empty());
    // Put in again, it is there again, on both.
    b.set("hq", "headquarters", T + 8);
    b.sync(&mut file, T + 9);
    a.sync(&mut file, T + 9);
    assert_eq!(a.with("hq"), Some("headquarters"));
}

#[test]
fn a_removed_starter_stays_removed_on_a_new_computer_and_a_brought_back_one_is_only_for_english() {
    let (mut a, mut file) = (Pc::new(), Vec::new());
    a.noted(T);
    a.remove("teh", T + 1);
    a.set("alot", "allot", T + 1);
    a.sync(&mut file, T + 2);
    let mut b = Pc::new();
    b.noted(T + 3);
    b.sync(&mut file, T + 3);
    assert_eq!((b.with("teh"), b.with("alot"), b.with("tehy")), (None, Some("allot"), Some("they")));
    assert_eq!(b.list, a.list);
    // An import that has the starting list's own pair brings it back as it came.
    b.list.add_text("teh\tthe\n");
    b.noted(T + 4);
    b.sync(&mut file, T + 4);
    a.sync(&mut file, T + 5);
    assert!(a.list.get("teh").unwrap().starter);
    // Made the owner's own on one computer, it is that on the other too.
    a.set("teh", "the", T + 6);
    a.sync(&mut file, T + 6);
    b.sync(&mut file, T + 7);
    assert!(!b.list.get("teh").unwrap().starter);
}

#[test]
fn a_slow_clock_does_not_lose_a_change_and_a_fast_one_does_not_win_for_ever() {
    let (mut fast, mut slow, mut file) = (Pc::new(), Pc::new(), Vec::new());
    fast.noted(T);
    slow.noted(T);
    // One computer is 70 years ahead, the other's battery is empty: it is 1970 there.
    fast.set("hq", "Head Quarters", T + 70 * YEAR);
    fast.sync(&mut file, T + 70 * YEAR);
    slow.sync(&mut file, 5);
    slow.set("hq", "headquarters", 6);
    slow.sync(&mut file, 7);
    fast.sync(&mut file, T + 70 * YEAR);
    assert_eq!(fast.with("hq"), Some("headquarters"));
    fast.remove("hq", T + 70 * YEAR);
    fast.sync(&mut file, T + 70 * YEAR);
    slow.sync(&mut file, 8);
    assert_eq!(slow.with("hq"), None);
}

#[test]
fn a_clock_years_ahead_ends_no_removal() {
    let mut pc = Pc::new();
    pc.noted(T);
    pc.word("oldname", T);
    pc.unword("oldname", T + 1);
    pc.word("Vexillary", T + 2);
    assert!(!pc.record.pruned(T + 70 * YEAR).words.items["oldname"].text.is_empty());
    // Where time really went by, it goes. One of the starting list doesn't.
    pc.remove("teh", T + 3);
    pc.word("Kelpie", T + 2 * YEAR);
    let later = pc.record.pruned(T + 2 * YEAR);
    assert!(!later.words.items.contains_key("oldname") && later.words.items.contains_key("Vexillary"));
    assert!(later.pairs.items["teh"].gone);
}

#[test]
fn what_was_there_before_the_first_time_yields_to_what_was_done_since() {
    // Both have lists from before: nobody knows how old what is in them is.
    let (mut a, mut b, mut file) = (Pc::new(), Pc::new(), Vec::new());
    for (pc, with) in [(&mut a, "Head Quarters"), (&mut b, "headquarters")] {
        pc.list.set("hq", with).unwrap();
        pc.words = vec!["Vexillary".into(), with.replace(' ', "-")];
        pc.noted(T);
    }
    a.set("hq", "Main Office", T + 1);
    a.unword("Vexillary", T + 1);
    a.sync(&mut file, T + 2);
    b.sync(&mut file, T + 3);
    a.sync(&mut file, T + 4);
    assert_eq!((a.with("hq"), b.with("hq")), (Some("Main Office"), Some("Main Office")));
    assert_eq!(b.words, ["headquarters", "Head-Quarters"], "its own stay in their order, and the other's come after");
    assert_eq!(a.words, ["Head-Quarters", "headquarters"]);
}

#[test]
fn a_new_computer_takes_everything_and_takes_nothing_away() {
    let (mut a, mut file) = (Pc::new(), Vec::new());
    a.noted(T);
    a.set("hq", "Head Quarters", T);
    a.word("Vexillary", T);
    a.sync(&mut file, T);
    let before = file.clone();
    let mut new = Pc::new();
    new.noted(T + 9);
    new.sync(&mut file, T + 9);
    assert_eq!(file, before);
    assert_eq!((new.with("hq"), new.words.len()), (Some("Head Quarters"), 1));
}

#[test]
fn what_a_newer_version_wrote_is_kept_where_it_was() {
    let text = json!({"v": 1, "folderOrder": {"at": 5, "ids": [3, 1]}, "signatures": [1],
        "autoCorrect": [
            {"replace": "hq", "with": "Head Quarters", "at": 7, "only": ["de"]},
            {"replace": "wether", "with": "whether", "starter": true, "at": 8},
            {"pattern": "a+", "with": "b"}, 7, {"replace": "x", "with": 9}],
        "dictionary": [{"word": "two words", "at": 1}, {"word": "Vexillary", "at": 1, "language": "en"}]});
    let mut file = text.to_string().into_bytes();
    let mut pc = Pc::new();
    pc.noted(T);
    pc.sync(&mut file, T);
    assert_eq!((pc.with("hq"), pc.with("wether"), pc.with("x")), (Some("Head Quarters"), None, None));
    assert_eq!(pc.words, ["Vexillary"]);
    pc.set("hq", "headquarters", T + 1);
    pc.unword("Vexillary", T + 1);
    pc.sync(&mut file, T + 2);
    let now: Value = serde_json::from_slice(&file).unwrap();
    assert_eq!((&now["folderOrder"], &now["signatures"]), (&text["folderOrder"], &text["signatures"]));
    let pairs = now["autoCorrect"].as_array().unwrap();
    assert_eq!(pairs.len(), 5);
    assert_eq!(pairs[0], json!({"replace": "hq", "with": "headquarters", "at": T + 1, "only": ["de"]}));
    for kept in text["autoCorrect"].as_array().unwrap().iter().skip(1) {
        assert!(pairs.contains(kept), "{kept}");
    }
    let words = now["dictionary"].as_array().unwrap();
    assert!(words.contains(&json!({"word": "two words", "at": 1})));
    assert!(words.contains(&json!({"word": "Vexillary", "gone": true, "at": T + 1, "language": "en"})));
    // This computer keeps them as well: they go along to another server, where there is nothing yet.
    let kept: OwnRecord = serde_json::from_value(serde_json::to_value(&pc.record).unwrap()).unwrap();
    assert_eq!(serde_json::from_slice::<Value>(&kept.to_file().unwrap()).unwrap(), now);
}

#[test]
fn a_file_that_is_none_is_left_alone() {
    for (text, why) in [
        ("[]", Unread::NotOurs),
        ("{}", Unread::NotOurs),
        (r#"{"v":"1"}"#, Unread::NotOurs),
        (r#"{"v":0}"#, Unread::NotOurs),
        (r#"{"v":1,"dictionary":{}}"#, Unread::NotOurs),
        (r#"{"v":1,"autoCorrect":[{"replace":"hq""#, Unread::NotOurs),
        (r#"{"v":2,"autoCorrect":[]}"#, Unread::Newer),
        ("\u{fffd}", Unread::NotOurs),
    ] {
        assert_eq!(OwnRecord::from_file(text.as_bytes()), Err(why), "{text}");
    }
    assert_eq!(OwnRecord::from_file(&vec![b' '; MAX_BYTES + 1]), Err(Unread::NotOurs));
    assert_eq!(OwnRecord::from_file(b" \r\n"), Ok(OwnRecord::default()));
    let deep = format!(r#"{{"v":1,"x":{}{}}}"#, "[".repeat(100_000), "]".repeat(100_000));
    assert_eq!(OwnRecord::from_file(deep.as_bytes()), Err(Unread::NotOurs));
}

#[test]
fn hostile_entries_do_nothing() {
    let long = "x".repeat(100_000);
    let file = json!({"v": 1,
        "autoCorrect": [
            {"replace": "a\nb", "with": "c", "at": 1}, {"replace": long, "with": "c"}, {"replace": "hq", "with": long},
            {"replace": "", "with": "c"}, {"replace": " hq ", "with": "c"}, {"replace": "ok", "with": "a\u{0}b"},
            {"replace": "tehy", "with": "the enemy", "starter": true, "at": T}, {"replace": "-", "at": 1}],
        "dictionary": [{"word": "a b"}, {"word": long}, {"word": ""}, {"word": "a\u{202e}b"}, {"gone": true}, null]});
    let mut bytes = file.to_string().into_bytes();
    let mut pc = Pc::new();
    pc.noted(T);
    pc.sync(&mut bytes, T);
    assert_eq!((pc.list, pc.words.len()), (List::default(), 0));
    // A time that is none counts for nothing: a change made here wins over it.
    let mut bytes =
        json!({"v": 1, "dictionary": [{"word": "Vexillary", "gone": true, "at": u64::MAX}, {"word": "Kelpie", "at": -5}]}).to_string().into_bytes();
    let mut pc = Pc::new();
    pc.noted(T);
    pc.word("Vexillary", T);
    pc.sync(&mut bytes, T);
    assert_eq!(pc.words, ["Vexillary", "Kelpie"]);
}

#[test]
fn more_than_the_lists_hold_does_not_fit() {
    let words = |from: usize, n: usize| (from..from + n).map(|n| json!({"word": format!("w{n}"), "at": 1})).collect::<Vec<_>>();
    let read = |words: Vec<Value>| OwnRecord::from_file(json!({"v": 1, "dictionary": words}).to_string().as_bytes()).unwrap();
    let (a, b) = (read(words(0, MAX_WORDS)), read(words(1, MAX_WORDS)));
    assert!(a.fits() && b.fits() && !a.merge(&b).fits());
    // Removals of a starting list are kept for good, and are as bounded.
    let starters = |n: usize| (0..n).map(|n| json!({"replace": format!("w{n}"), "starter": true, "at": 1})).collect::<Vec<_>>();
    let read_pairs = |pairs: Vec<Value>| OwnRecord::from_file(json!({"v": 1, "autoCorrect": pairs}).to_string().as_bytes()).unwrap();
    assert!(read_pairs(starters(MAX_ENTRIES)).fits() && !read_pairs(starters(MAX_ENTRIES + 1)).fits());
    let gone: Vec<Value> = (0..MAX_REMOVED + 9).map(|n| json!({"word": format!("w{n}"), "gone": true, "at": T + n as u64})).collect();
    let kept = read(gone).pruned(T);
    assert_eq!(kept.words.items.len(), MAX_REMOVED);
    assert!(!kept.words.items.contains_key("w8") && kept.words.items.contains_key("w9"), "the oldest go");
}

#[test]
fn a_full_list_takes_a_new_entry_for_one_that_is_the_starting_lists_again() {
    let mut mine = List::default();
    for n in 0..MAX_ENTRIES - 1 {
        mine.set(&format!("w{n}"), "word").unwrap();
    }
    mine.set("yuo", "yuo!").unwrap();
    let mut pc = Pc { list: mine, ..Pc::new() };
    pc.noted(T);
    let there = json!({"v": 1, "autoCorrect": [
        {"replace": "yuo", "with": "you", "starter": true, "at": T}, {"replace": "abc", "with": "alphabet", "at": T}]});
    pc.sync(&mut there.to_string().into_bytes(), T);
    assert_eq!((pc.with("abc"), pc.with("yuo")), (Some("alphabet"), Some("you")));
}

#[test]
fn an_older_version_that_drops_the_record_starts_as_new() {
    // It wrote the settings without the record, after one more word was taught to it.
    let (mut a, mut file) = (Pc::new(), Vec::new());
    a.noted(T);
    a.set("hq", "Head Quarters", T);
    a.sync(&mut file, T);
    let mut old = Pc { record: OwnRecord::default(), first: true, ..a.clone() };
    old.words.push("Vexillary".into());
    old.list.set("hq", "headquarters").unwrap();
    a.set("asap", "as soon as possible", T + 1);
    a.sync(&mut file, T + 1);
    old.noted(T + 2);
    old.sync(&mut file, T + 2);
    assert_eq!((old.with("hq"), old.with("asap")), (Some("Head Quarters"), Some("as soon as possible")), "the dated change wins");
    assert_eq!(old.words, ["Vexillary"], "and what is new is kept");
}

#[test]
fn nothing_of_the_entries_is_in_debug_output() {
    let mut pc = Pc::new();
    pc.noted(T);
    pc.set("hq", "Head Quarters", T);
    pc.word("Vexillary", T);
    let said = format!("{:?}", pc.record);
    assert!(!said.contains("Quarters") && !said.contains("Vexillary"), "{said}");
}

proptest! {
    /// Whatever two computers do, with whatever clocks, and in whatever order they come together:
    /// in the end they have the same, and nothing is written any more.
    #[test]
    fn two_computers_come_to_the_same(ops in proptest::collection::vec((0..2usize, 0..5u8, 0..4usize, 0..1_000u64), 0..40)) {
        let texts = ["teh", "hq", "Kelpie", "don\u{2019}t"];
        let mut pcs = [Pc::new(), Pc::new()];
        let mut file = Vec::new();
        for (who, what, text, now) in ops {
            let (pc, text) = (&mut pcs[who], texts[text]);
            match what {
                0 => drop(pc.list.set(text, &format!("with {now}"))),
                1 => drop(pc.list.remove(text)),
                2 => if !pc.words.iter().any(|w| w == text) { pc.words.push(text.into()) },
                3 => pc.words.retain(|w| w != text),
                _ => {}
            }
            pc.noted(now);
            if what == 4 {
                pc.sync(&mut file, now);
            }
        }
        for now in [1, 2, 3] {
            for pc in &mut pcs {
                pc.noted(now).sync(&mut file, now);
            }
        }
        let [a, b] = &pcs;
        prop_assert_eq!(&a.list, &b.list);
        let sorted = |pc: &Pc| { let mut w = pc.words.clone(); w.sort(); w };
        prop_assert_eq!(sorted(a), sorted(b));
        let before = file.clone();
        pcs[0].sync(&mut file, 9);
        prop_assert_eq!(file, before);
    }

    #[test]
    fn any_bytes_are_read_without_a_panic(bytes in proptest::collection::vec(any::<u8>(), 0..300)) {
        let _ = OwnRecord::from_file(&bytes);
    }

    #[test]
    fn any_entries_are_read_and_written(text in ".{0,80}", with in ".{0,80}", at in any::<u64>(), gone in any::<bool>()) {
        let file = json!({"v": 1, "autoCorrect": [{"replace": text, "with": with, "at": at}, {"replace": text, "at": at}],
            "dictionary": [{"word": text, "gone": gone, "at": at}]});
        let record = OwnRecord::from_file(file.to_string().as_bytes()).unwrap();
        let (list, words) = record.give(&List::default(), &[]);
        let mut again = record.clone();
        prop_assert!(!again.note(&list, &words, T, false));
        prop_assert_eq!(OwnRecord::from_file(&record.to_file().unwrap()).unwrap(), record);
    }
}

#[test]
fn every_entry_of_the_starting_list_is_one_the_record_takes() {
    for (replace, with) in STARTER {
        let item = Of::Pairs.read(&json!({"replace": replace, "with": with, "starter": true}));
        assert!(item.is_some_and(|i| i.starter && !i.gone), "{replace}");
    }
}
