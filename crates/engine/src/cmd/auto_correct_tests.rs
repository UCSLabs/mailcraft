// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The owner's autocorrect list, and what `compose.type` does with it.

use mailcraft_model::auto_correct::{List, MAX_FILE, STARTER};
use mailcraft_spell::{BuiltIn, EN_US_TAG, HostChecker as _};
use mailcraft_time::{Date, DateTime};
use serde_json::{Value, json};

use crate::cmd::{base64_decode, base64_encode};
use crate::{Prefs, Session, sample};

/// A message being written, with a list of one entry.
fn session() -> Session {
    let now = DateTime::new(Date::new(2026, 10, 14).unwrap(), 16, 0, 0).unwrap().to_timestamp(0);
    let mut s = Session::at(sample::mailbox(now, 0), now, 0);
    run(&mut s, "mail.new", json!({"to": "maya@lumen.example"}));
    run(&mut s, "compose.set", json!({"body": ""}));
    s.prefs.auto_correct_list = List::empty();
    run(&mut s, "autoCorrect.set", json!({"replace": "teh", "with": "the"}));
    s
}

/// Nothing in the list to start with is a word, and all that goes in is.
#[test]
fn the_list_to_start_with_is_slips_and_words() {
    let right = |word: &str| BuiltIn.check(EN_US_TAG, word).unwrap().is_empty();
    for (replace, with) in STARTER {
        let mut capital = replace.to_string();
        capital.get_mut(..1).unwrap().make_ascii_uppercase();
        assert!(!right(replace) && !right(&capital), "{replace} is a word");
        assert!(with.split(' ').all(right), "{with}");
    }
}

#[test]
fn the_list_to_start_with_works_at_once_in_english() {
    let mut s = session();
    s.prefs = serde_json::from_str("{}").unwrap();
    let list = run(&mut s, "autoCorrect.list", json!({}));
    let entries = list["entries"].as_array().unwrap();
    assert_eq!(entries.len(), STARTER.len());
    assert!(entries.contains(&json!({"replace": "teh", "with": "the", "starter": true})));
    keys(&mut s, "waht teh ");
    assert_eq!(body(&s), "What the ");
    // In another language, not a letter: but what the owner puts in goes for that one too.
    let german = |s: &mut Session, text: &str| {
        for c in text.chars() {
            run(s, "compose.type", json!({"text": c.to_string(), "autoCorrect": true, "capitalLanguage": "de-DE"}));
        }
    };
    german(&mut s, "teh ");
    assert_eq!(body(&s), "What the teh ");
    assert_eq!(run(&mut s, "autoCorrect.set", json!({"replace": "teh", "with": "the"}))["done"], "changed");
    german(&mut s, "teh ");
    assert_eq!(body(&s), "What the teh the ");
    // Removed, it stays so in the next run.
    run(&mut s, "autoCorrect.remove", json!({"replace": "teh"}));
    let text = serde_json::to_string(&s.prefs).unwrap();
    assert!(text.contains(r#""autoCorrectList":[{"replace":"teh"}]"#), "{text}");
    s.prefs = serde_json::from_str(&text).unwrap();
    assert!(s.run("autoCorrect.remove", &json!({"replace": "teh"})).is_err());
    assert_eq!(s.prefs.auto_correct_list.len(), STARTER.len() - 1);
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// Type `text` as the window's keyboard sends it.
fn keys(s: &mut Session, text: &str) {
    for c in text.chars() {
        let mut params = json!({"text": c.to_string(), "autoCorrect": true});
        if c.is_whitespace() {
            params["autoCapitalize"] = json!(true);
            params["autoLink"] = json!(true);
        }
        if c == ' ' {
            params["autoList"] = json!(true);
        }
        run(s, "compose.type", params);
    }
}

fn body(s: &Session) -> String {
    s.compose.as_ref().unwrap().body.plain()
}

#[test]
fn the_list_is_added_to_changed_and_taken_from() {
    let mut s = session();
    assert_eq!(run(&mut s, "autoCorrect.set", json!({"replace": "adn", "with": "and"})), json!({"done": "added", "entries": 2}));
    assert_eq!(run(&mut s, "autoCorrect.set", json!({"replace": "adn", "with": "and"}))["done"], "unchanged");
    assert_eq!(run(&mut s, "autoCorrect.set", json!({"replace": "anD", "with": "and", "was": "adn"})), json!({"done": "changed", "entries": 2}));
    assert_eq!(
        run(&mut s, "autoCorrect.list", json!({})),
        json!({"on": true, "entries": [{"replace": "anD", "with": "and"}, {"replace": "teh", "with": "the"}]})
    );
    assert_eq!(run(&mut s, "autoCorrect.remove", json!({"replace": "anD"})), json!({"entries": 1}));
    for (id, params) in [
        ("autoCorrect.remove", json!({"replace": "anD"})),
        ("autoCorrect.set", json!({"replace": "", "with": "x"})),
        ("autoCorrect.set", json!({"replace": "x"})),
        ("autoCorrect.set", json!({"replace": "x", "with": "a\nb"})),
        ("autoCorrect.set", json!({"replace": "x", "with": "x"})),
        ("autoCorrect.set", json!({"replace": "x", "with": "y", "extra": 1})),
    ] {
        assert!(s.run(id, &params).is_err(), "{id} {params}");
    }
    assert_eq!(s.prefs.auto_correct_list.len(), 1);
    // A change that isn't taken leaves the entry it was to change.
    assert!(s.run("autoCorrect.set", &json!({"replace": ":", "with": "x", "was": "teh"})).is_err());
    assert_eq!(s.prefs.auto_correct_list.len(), 1);
}

#[test]
fn the_list_is_a_preference_kept_between_runs() {
    let s = session();
    let text = serde_json::to_string(&s.prefs).unwrap();
    assert!(text.contains(r#""autoCorrectList":[{"replace":"teh","with":"the"}]"#), "{text}");
    let back = serde_json::from_str::<Prefs>(&text).unwrap();
    assert_eq!((back.auto_correct_list.len(), back.auto_correct_list.get("teh")), (STARTER.len(), s.prefs.auto_correct_list.get("teh")));
    // Settings from before it, and ones somebody spoilt.
    let old = serde_json::from_str::<Prefs>("{}").unwrap();
    assert!(old.auto_correct && old.auto_correct_list.is_untouched());
    assert!(!serde_json::to_string(&old).unwrap().contains("autoCorrectList"));
    assert!(serde_json::from_str::<Prefs>(r#"{"autoCorrectList": {"teh": 3}}"#).unwrap().auto_correct_list.is_untouched());
    // The options say whether it is on, not what is in it.
    let mut s = s;
    let options = run(&mut s, "file.options", json!({}));
    assert_eq!((options.get("autoCorrect"), options.get("autoCorrectList")), (Some(&json!(true)), None));
}

#[test]
fn a_text_file_goes_out_and_comes_in() {
    let mut s = session();
    let out = run(&mut s, "autoCorrect.export", json!({}));
    assert_eq!(out["name"], "autocorrect.txt");
    assert_eq!(base64_decode(out["data"].as_str().unwrap()).unwrap(), b"teh\tthe\n");
    let file = base64_encode("teh\tten\nadn\tand\nnothing here\n".as_bytes());
    assert_eq!(run(&mut s, "autoCorrect.import", json!({"data": file})), json!({"added": 1, "changed": 1, "leftOut": 1, "entries": 2}));
    for data in [base64_encode(b"\xff\xfe\x00"), base64_encode(b"nothing here\n"), "A".repeat(MAX_FILE * 2)] {
        assert!(s.run("autoCorrect.import", &json!({"data": data})).is_err());
    }
    assert_eq!(s.prefs.auto_correct_list.len(), 2);
    let mut empty = Session::new(Default::default());
    empty.prefs.auto_correct_list = List::empty();
    assert!(empty.run("autoCorrect.export", &json!({})).is_err());
}

#[test]
fn what_is_typed_is_replaced_and_undo_puts_it_back() {
    let mut s = session();
    keys(&mut s, "teh cat adn teh, dog ");
    assert_eq!(body(&s), "The cat adn the, dog ");
    let mut s = session();
    keys(&mut s, "a teh ");
    assert_eq!(body(&s), "A the ");
    run(&mut s, "compose.undo", json!({}));
    assert_eq!(body(&s), "A teh ");
    keys(&mut s, "x ");
    assert_eq!(body(&s), "A teh x ");
}

#[test]
fn not_when_it_is_off_nor_without_the_keyboards_word() {
    let mut s = session();
    run(&mut s, "file.options", json!({"autoCorrect": false}));
    keys(&mut s, "a teh ");
    assert_eq!(body(&s), "A teh ");
    let mut s = session();
    run(&mut s, "compose.type", json!({"text": "a teh "}));
    run(&mut s, "compose.type", json!({"text": "teh"}));
    run(&mut s, "compose.type", json!({"text": " "}));
    run(&mut s, "edit.paste", json!({"text": "teh"}));
    keys(&mut s, " ");
    assert_eq!(body(&s), "a teh teh teh ");
}

#[test]
fn an_address_put_in_is_a_link() {
    let mut s = session();
    run(&mut s, "autoCorrect.set", json!({"replace": "mysite", "with": "https://example.org"}));
    keys(&mut s, "see mysite ");
    assert_eq!(s.compose.as_ref().unwrap().body.text().style_at(6).link.as_deref(), Some("https://example.org"));
}

#[test]
fn in_a_signature_being_written_too() {
    let mut s = session();
    let name = s.mailbox.signatures.first().unwrap().name.clone();
    run(&mut s, "signature.open", json!({"name": name}));
    keys(&mut s, "teh team ");
    assert!(s.doc().unwrap().0.plain().contains("the team "), "{}", s.doc().unwrap().0.plain());
}

/// The address a correction puts in is a link, and one Undo takes back both.
#[test]
fn one_undo_takes_back_a_correction_and_its_link() {
    let mut s = session();
    run(&mut s, "autoCorrect.set", json!({"replace": "mysite", "with": "https://example.org"}));
    let link = |s: &Session| s.compose.as_ref().unwrap().body.text().style_at(6).link;
    for end in [" ", "\n"] {
        run(&mut s, "compose.set", json!({"body": ""}));
        keys(&mut s, &format!("see mysite{end}"));
        assert!(link(&s).is_some());
        run(&mut s, "compose.undo", json!({}));
        assert_eq!((body(&s), link(&s)), (format!("See mysite{end}"), None));
        run(&mut s, "compose.redo", json!({}));
        assert!(body(&s).ends_with(&format!("See https://example.org{end}")) && link(&s).is_some());
    }
    // An address typed out keeps the link as a step of its own.
    run(&mut s, "compose.set", json!({"body": ""}));
    keys(&mut s, "see https://example.net ");
    assert!(link(&s).is_some());
    run(&mut s, "compose.undo", json!({}));
    assert_eq!((body(&s), link(&s)), ("See https://example.net ".into(), None));
}

#[test]
fn several_characters_at_once_are_corrected_as_one_by_one() {
    let mut s = session();
    let commit = |s: &mut Session, text: &str| {
        run(s, "compose.type", json!({"text": text, "autoCorrect": true}));
    };
    commit(&mut s, "see teh cat, teh.example teh\nteh");
    assert_eq!(body(&s), "see the cat, teh.example the\nteh");
    commit(&mut s, " teh");
    assert_eq!(body(&s), "see the cat, teh.example the\nthe teh");
    commit(&mut s, ". ");
    assert_eq!(body(&s), "see the cat, teh.example the\nthe the. ");
    run(&mut s, "compose.set", json!({"body": ""}));
    commit(&mut s, "see teh\r\nteh cat\r\n");
    assert_eq!(body(&s), "see the\nthe cat\n");
    run(&mut s, "compose.set", json!({"body": "see the cat, teh.example"}));
    // Over a selection, and without the keyboard's word as it is.
    run(&mut s, "compose.select", json!({"from": 0, "to": 11}));
    commit(&mut s, "teh dog");
    assert!(body(&s).starts_with("the dog, "));
    run(&mut s, "compose.set", json!({"body": ""}));
    run(&mut s, "compose.type", json!({"text": "teh cat "}));
    assert_eq!(body(&s), "teh cat ");
}

/// More than there is room for goes in whole or not at all.
#[test]
fn several_characters_there_is_no_room_for_change_nothing() {
    let mut s = session();
    let long = "x".repeat(mailcraft_model::rich::MAX_CHARS - 6);
    run(&mut s, "compose.set", json!({"body": long}));
    run(&mut s, "compose.select", json!({"from": 0}));
    assert!(s.run("compose.type", &json!({"text": "teh cat ", "autoCorrect": true})).is_err());
    assert_eq!(body(&s), long);
    // What a correction takes of the room is never missed by what was typed: then it goes in as typed.
    run(&mut s, "autoCorrect.set", json!({"replace": "omw", "with": "on my way"}));
    let long = "x".repeat(mailcraft_model::rich::MAX_CHARS - 10);
    run(&mut s, "compose.set", json!({"body": long}));
    run(&mut s, "compose.select", json!({"from": 0}));
    run(&mut s, "compose.type", json!({"text": "omw y", "autoCorrect": true}));
    assert_eq!(body(&s), format!("omw y{long}"));
    run(&mut s, "compose.undo", json!({}));
    assert_eq!(body(&s), long);
}

#[test]
fn a_file_with_only_what_the_list_has_is_taken() {
    let mut s = session();
    let file = base64_encode(b"teh\tthe\nnothing here\n");
    assert_eq!(run(&mut s, "autoCorrect.import", json!({"data": file})), json!({"added": 0, "changed": 0, "leftOut": 1, "entries": 1}));
}

/// The entry in `was` goes, and that is a change, also when the list had the pair that takes its place.
#[test]
fn an_entry_that_gives_way_to_one_that_is_there_is_a_change() {
    let mut s = session();
    run(&mut s, "autoCorrect.set", json!({"replace": "adn", "with": "and"}));
    let set = json!({"replace": "adn", "with": "and", "was": "teh"});
    assert_eq!(run(&mut s, "autoCorrect.set", set.clone()), json!({"done": "changed", "entries": 1}));
    assert_eq!(run(&mut s, "autoCorrect.set", set), json!({"done": "unchanged", "entries": 1}));
}

/// A large file at a path is refused by its size, before any of it is read.
#[test]
fn a_file_that_is_too_large_is_refused_by_its_size() {
    let dir = std::env::temp_dir().join(format!("mc-auto-correct-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("list.txt");
    std::fs::File::create(&path).unwrap().set_len(MAX_FILE as u64 + 1).unwrap();
    assert!(matches!(crate::io::read_regular_file(&path, MAX_FILE as u64), Err(crate::io::ReadError::TooLarge)));
    let said = session().run("autoCorrect.import", &json!({"path": path.to_str().unwrap()})).unwrap_err().to_string();
    assert!(said.contains("4 MB"), "{said}");
    std::fs::write(&path, "adn\tand\n").unwrap();
    assert_eq!(run(&mut session(), "autoCorrect.import", json!({"path": path.to_str().unwrap()}))["added"], 1);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_file_without_an_entry_is_refused_and_one_for_a_full_list_is_not() {
    let mut s = session();
    for empty in ["", "\n  \n", "nothing here\n"] {
        assert!(s.run("autoCorrect.import", &json!({"data": base64_encode(empty.as_bytes())})).is_err(), "{empty:?}");
    }
    let many: String = (0..mailcraft_model::auto_correct::MAX_ENTRIES).map(|n| format!("x{n}y\tz{n}\n")).collect();
    run(&mut s, "autoCorrect.import", json!({"data": base64_encode(many.as_bytes())}));
    let said = run(&mut s, "autoCorrect.import", json!({"data": base64_encode(b"adn\tand\n")}));
    assert_eq!((said["added"].as_u64(), said["leftOut"].as_u64()), (Some(0), Some(1)), "{said}");
}
