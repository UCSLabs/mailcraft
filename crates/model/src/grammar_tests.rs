// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use crate::grammar::{clean_replacement, languagetool_language, shown_text};

#[test]
fn spelling_tags_become_languagetool_languages() {
    assert_eq!(languagetool_language("en_GB").as_deref(), Some("en-GB"));
    assert_eq!(languagetool_language("en-GB").as_deref(), Some("en-GB"));
    assert_eq!(languagetool_language("en-US-x-builtin").as_deref(), Some("en-US"));
    assert_eq!(languagetool_language("de_DE.UTF-8").as_deref(), Some("de-DE"));
    assert_eq!(languagetool_language("sr_RS@latin").as_deref(), Some("sr-RS"));
    assert_eq!(languagetool_language("FR").as_deref(), Some("fr"));
    assert_eq!(languagetool_language("pt_br").as_deref(), Some("pt-BR"));
    assert_eq!(languagetool_language("ca-ES-valencia").as_deref(), Some("ca-ES-valencia"));
}

#[test]
fn what_is_no_language_tag_is_refused() {
    for tag in ["", " ", "-", "e", "english", "en GB", "en/GB", "en&x=1", "en-", "1n-GB", "en-GB-a-b-c", "en-toolongsubtag", "é"] {
        assert_eq!(languagetool_language(tag), None, "{tag:?}");
    }
}

#[test]
fn a_servers_text_is_cut_and_has_no_controls() {
    assert_eq!(shown_text("one\ntwo\u{7}", 100), "one two ");
    assert_eq!(shown_text("abcdef", 3), "abc…");
    assert_eq!(shown_text("😀😀😀", 2), "😀😀…");
}

#[test]
fn a_suggestion_is_one_plain_line() {
    assert_eq!(clean_replacement("their").as_deref(), Some("their"));
    assert_eq!(clean_replacement("").as_deref(), Some(""));
    assert_eq!(clean_replacement("two\nlines"), None);
    assert_eq!(clean_replacement("right\u{202E}left"), None);
    assert_eq!(clean_replacement("zero\u{200B}width"), None);
    assert_eq!(clean_replacement("\u{061C}word"), None, "the Arabic Letter Mark is invisible");
    for hidden in [
        '\u{00AD}',
        '\u{034F}',
        '\u{180E}',
        '\u{2028}',
        '\u{2029}',
        '\u{2065}',
        '\u{206A}',
        '\u{206F}',
        '\u{FEFF}',
        '\u{FFF9}',
        '\u{FFFB}',
        '\u{E0001}',
        '\u{E0020}',
        '\u{E007F}',
    ] {
        assert_eq!(clean_replacement(&format!("wo{hidden}rd")), None, "{hidden:?} shows nothing");
    }
    assert_eq!(clean_replacement("I \u{2764}\u{FE0F} it").as_deref(), Some("I \u{2764}\u{FE0F} it"), "an emoji's own selector");
    for stray in ["word\u{E0101}\u{E0102}", "\u{FE0F}word", "two \u{FE00}words", "a\u{180B}\u{180F}"] {
        assert_eq!(clean_replacement(stray), None, "{stray:?}");
    }
    assert_eq!(clean_replacement("كلمة").as_deref(), Some("كلمة"), "Arabic itself is welcome");
    assert_eq!(clean_replacement("\u{fffc}"), None);
    assert_eq!(clean_replacement(&"a".repeat(121)), None);
    assert_eq!(clean_replacement(&"a".repeat(120)).map(|s| s.len()), Some(120));
}
