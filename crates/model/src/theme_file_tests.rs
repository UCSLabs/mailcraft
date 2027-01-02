// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A theme file (#1203) is colours and nothing else: anything more is refused whole, whatever it
//! is, and nothing of a refused file is repeated.

use proptest::prelude::*;
use serde_json::{Value, json};

use crate::Rgb;
use crate::theme_file::{MAX_BYTES, MAX_NAME, Part, Refused, ThemeFile};

fn theme() -> Value {
    json!({"mailcraftTheme": 1, "name": "Slate", "base": "dark", "colors": {"window": "#23282f", "accent": "#7FB4E6"}})
}

fn with(key: &str, value: Value) -> Value {
    let mut t = theme();
    t[key] = value;
    t
}

#[test]
fn a_theme_is_read_and_written_back_the_same() {
    let t = ThemeFile::parse(theme().to_string().as_bytes()).unwrap();
    assert_eq!((t.name(), t.dark()), ("Slate", true));
    assert_eq!(t.colors().get(Part::Window), Some(Rgb(0x23, 0x28, 0x2F)));
    assert_eq!(t.colors().get(Part::Ink), None);
    assert!(t.is_named(" sLATE ") && !t.is_named("Slat"));
    assert_eq!(ThemeFile::from_value(&t.to_value()).unwrap(), t);
    // A byte-order mark, as some editors write, is no reason to refuse it.
    assert_eq!(ThemeFile::parse(format!("\u{feff}{}", theme()).as_bytes()).unwrap(), t);
}

#[test]
fn every_part_has_a_key_of_its_own() {
    for part in Part::ALL {
        let t = ThemeFile::from_value(&with("colors", json!({part.key(): "#101010"}))).unwrap();
        for other in Part::ALL {
            assert_eq!(t.colors().get(other).is_some(), other == part, "{part:?} {other:?}");
        }
    }
}

#[test]
fn anything_that_is_not_a_color_setting_is_refused() {
    for (key, value) in [
        ("font", json!("/etc/passwd")),
        ("include", json!("https://example.org/theme.json")),
        ("script", json!("rm -rf /")),
        ("backgroundImage", json!("file:///home/someone/.ssh/id_ed25519")),
        ("__proto__", json!({"a": 1})),
    ] {
        assert_eq!(ThemeFile::from_value(&with(key, value.clone())), Err(Refused::Unknown), "{key}");
        assert_eq!(ThemeFile::from_value(&with("colors", json!({key: value}))), Err(Refused::Unknown), "{key} in colors");
    }
    let long = "x".repeat(41);
    for (key, value, why) in [
        ("mailcraftTheme", json!(2), Refused::Newer),
        ("mailcraftTheme", json!("1"), Refused::NotATheme),
        ("mailcraftTheme", json!(0), Refused::NotATheme),
        ("mailcraftTheme", json!(null), Refused::NotATheme),
        ("name", json!(""), Refused::Name),
        ("name", json!("\u{202e}\u{200b}"), Refused::Name),
        ("name", json!(long), Refused::Name),
        ("name", json!(7), Refused::Name),
        ("base", json!("system"), Refused::Base),
        ("base", json!(true), Refused::Base),
        ("colors", json!([]), Refused::NotATheme),
        ("colors", json!(null), Refused::NotATheme),
    ] {
        assert_eq!(ThemeFile::from_value(&with(key, value.clone())), Err(why), "{key}: {value}");
    }
    for bad in [json!("red"), json!("#12345"), json!("#+12345"), json!("123456"), json!(" #123456"), json!("#1234567"), json!("#12345é"), json!(5)] {
        assert_eq!(ThemeFile::from_value(&with("colors", json!({"text": bad}))), Err(Refused::Color("text")), "{bad}");
    }
}

#[test]
fn a_background_text_could_not_be_read_on_is_refused() {
    for key in ["window", "panel", "surface", "ribbon"] {
        for (base, color) in [("dark", "#808080"), ("dark", "#FFFFFF"), ("light", "#808080"), ("light", "#000000")] {
            let mut t = with("colors", json!({key: color}));
            t["base"] = json!(base);
            assert_eq!(ThemeFile::from_value(&t), Err(Refused::Background(key)), "{base} {color}");
        }
    }
    // The title bar's words are black or white, whichever reads: it takes any colour.
    assert!(ThemeFile::from_value(&with("colors", json!({"titleBar": "#808080"}))).is_ok());
}

#[test]
fn a_large_or_deep_file_is_refused_unread() {
    let mut padded = theme().to_string().into_bytes();
    padded.resize(MAX_BYTES, b' ');
    assert!(ThemeFile::parse(&padded).is_ok());
    padded.push(b' ');
    assert_eq!(ThemeFile::parse(&padded), Err(Refused::TooLarge));
    assert_eq!(ThemeFile::parse("[".repeat(MAX_BYTES).as_bytes()), Err(Refused::NotATheme));
}

/// What is hidden in a name doesn't reach the window: a name is one line, as it reads.
#[test]
fn a_name_is_kept_without_what_does_not_show() {
    let t = ThemeFile::from_value(&with("name", json!("Sla\u{202e}te\u{200b}\n"))).unwrap();
    assert!(t.name().chars().all(|c| !c.is_control() && !mailcraft_names::is_format(c)), "{:?}", t.name());
}

proptest! {
    #[test]
    fn any_bytes_are_read_or_refused(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
        let _ = ThemeFile::parse(&bytes);
    }

    /// A refusal never repeats what the file says.
    #[test]
    fn a_refusal_says_nothing_of_the_file(key in "[a-z]{12,20}", text in "[a-z]{12,20}") {
        for t in [with(&key, json!(text)), with("colors", json!({"text": text})), with("base", json!(text))] {
            let said = ThemeFile::from_value(&t).unwrap_err().to_string();
            prop_assert!(!said.contains(&key) && !said.contains(&text));
        }
    }

    /// One that is taken is the same after it is written and read again.
    #[test]
    fn a_theme_taken_survives_the_settings(name in "\\PC{0,45}", dark: bool, colors in proptest::collection::vec((0usize..11, any::<[u8; 3]>()), 0..12)) {
        let colors: serde_json::Map<String, Value> =
            colors.into_iter().map(|(i, [r, g, b])| (Part::ALL[i].key().to_string(), json!(Rgb(r, g, b).hex()))).collect();
        let file = json!({"mailcraftTheme": 1, "name": name, "base": if dark { "dark" } else { "light" }, "colors": colors});
        if let Ok(t) = ThemeFile::from_value(&file) {
            prop_assert_eq!(ThemeFile::parse(t.to_value().to_string().as_bytes()).unwrap(), t);
        }
    }
}

#[test]
fn a_theme_is_renamed_to_the_first_name_that_is_free() {
    let t = ThemeFile::parse(theme().to_string().as_bytes()).unwrap();
    let other = t.renamed(|n| n == "Slate 2").unwrap();
    assert_eq!((other.name(), other.dark(), other.colors()), ("Slate 3", t.dark(), t.colors()));
    // The longest name stays within the most, cut between characters.
    let long = ThemeFile::from_value(&with("name", json!("é".repeat(MAX_NAME)))).unwrap().renamed(|_| false).unwrap();
    assert_eq!(long.name(), format!("{} 2", "é".repeat(MAX_NAME - 2)));
    assert_eq!(ThemeFile::from_value(&long.to_value()).unwrap(), long);
    assert_eq!(t.renamed(|_| true), None);
}
