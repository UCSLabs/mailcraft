// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #3702: names in the order of the reader's language.

use mailcraft_i18n::Lang;

use super::{first_letter, name_order};

/// `alphabet`'s letters, small and as capitals, come out in its order, each under itself, and none
/// of them between a letter and another word that begins with it.
fn runs(lang: Lang, alphabet: &str) {
    let letters: Vec<char> = alphabet.chars().collect();
    for pair in letters.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        assert!(name_order(&format!("{a}zz"), lang) < name_order(&b.to_uppercase().to_string(), lang), "{lang:?}: {a} {b}");
    }
    for c in letters {
        let capital = c.to_uppercase().next();
        assert_eq!(
            (first_letter(&format!(" {c}x"), lang), first_letter(&format!("{}x", c.to_uppercase()), lang)),
            (capital, capital),
            "{lang:?}: {c}"
        );
    }
}

#[test]
fn each_languages_letters_are_in_the_order_of_its_alphabet() {
    for (lang, alphabet) in [
        (Lang::English, "abcdefghijklmnopqrstuvwxyz"),
        (Lang::Spanish, "abcdefghijklmnñopqrstuvwxyz"),
        (Lang::Romanian, "aăâbcdefghiîjklmnopqrsștțuvwxyz"),
        (Lang::Hungarian, "abcdefghijklmnoöpqrstuüvwxyz"),
        (Lang::Polish, "aąbcćdeęfghijklłmnńoópqrsśtuvwxyzźż"),
        (Lang::Slovenian, "abcčćdđefghijklmnopqrsštuvwxyzž"),
        (Lang::Czech, "abcčdefghijklmnopqrřsštuvwxyzž"),
        (Lang::Turkish, "abcçdefgğhijklmnoöpqrsştuüvwxyz"),
        (Lang::Finnish, "abcdefghijklmnopqrstuvwxyzåäö"),
    ] {
        runs(lang, alphabet);
    }
}

#[test]
fn a_letter_written_in_two_ways_is_one() {
    for (lang, a, b) in [(Lang::Romanian, "Şerban", "Șerban"), (Lang::Hungarian, "Őri", "Öri"), (Lang::Finnish, "Øst", "Öst")] {
        assert_eq!((name_order(a, lang), first_letter(a, lang)), (name_order(b, lang), first_letter(b, lang)), "{lang:?}");
    }
}

#[test]
fn an_accent_that_makes_no_letter_does_not_count() {
    for lang in Lang::ALL {
        assert_eq!(name_order("É\u{e8}\u{ea} e\u{301}, ß-Ý", lang), "eee e, ss-y", "{lang:?}");
    }
    assert_eq!(name_order("Müller, Jürgen", Lang::German), "muller, jurgen");
    assert_eq!(name_order("王 小明", Lang::English), "王 小明");
    // One order and one heading: a letter that isn't F or Greek M has neither's.
    assert_eq!(["ﬁnn", "Finn", "µTorrent", "Μαρία"].map(|name| first_letter(name, Lang::English)), ['ﬁ', 'F', 'µ', 'Μ'].map(Some));
    for none in ["", "  ", "42", "(Acme)", "\u{301}a", "\u{345}Ann"] {
        assert_eq!(first_letter(none, Lang::English), None, "{none:?}");
    }
}
