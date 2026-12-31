// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The ways hunspell(5) writes flags, and the directives the French dictionaries rely on (#2238).
//! Every dictionary here is made up for the test.

use super::*;

fn marked<'a>(dict: &Dictionary, text: &'a str) -> Vec<&'a str> {
    dict.check_text(text, 100).into_iter().filter_map(|r| text.get(r)).collect()
}

/// French-like: two-character flags, elision prefixes that a suffix's continuation flags allow,
/// accented endings, a word that needs an affix, one that is forbidden, and `.` in `WORDCHARS`.
const LONG_AFF: &str = "SET UTF-8\nFLAG long\nNEEDAFFIX ()\nFORBIDDENWORD {}\nNOSUGGEST --\nWORDCHARS -'.\nICONV 1\nICONV ’ '\n\
PFX L' Y 1\nPFX L' 0 l' [aeéiou]\n\
PFX D' Y 1\nPFX D' 0 d' [aeéiou]\n\
SFX S. Y 2\nSFX S. 0 0/L'D' .\nSFX S. 0 s/D' .\n\
SFX a0 Y 2\nSFX a0 er âmes/L' [^cg]er\nSFX a0 ger geâmes ger\n";
const LONG_DIC: &str = "9\narbre/S.\nécole/S.\naimer/a0\nmanger/a0\nchant/()S.\nparl/()a0\nhopital/{}\netc.\nzut/--\n";

#[test]
fn long_flags_continuations_and_elisions() {
    let dict = Dictionary::parse(LONG_AFF, LONG_DIC).unwrap();
    for word in ["arbre", "arbres", "l'arbre", "l’arbre", "L'arbre", "d'arbres", "L'école", "écoles", "aimâmes", "mangeâmes", "chants", "etc.", "zut"]
    {
        assert!(dict.is_correct(word), "{word}");
    }
    // `l'` is allowed by the singular's continuation flags only, `d'` by both; `L'` only before a vowel.
    for word in ["l'arbres", "l'chant", "mangeames", "aimeâmes", "arbrz", "l'arbrz"] {
        assert!(!dict.is_correct(word), "{word}");
    }
}

#[test]
fn a_needaffix_stem_and_a_forbidden_word_are_not_words() {
    let dict = Dictionary::parse(LONG_AFF, LONG_DIC).unwrap();
    // `chant` has a zero affix (`SFX S. 0 0`); `parl` has none, so it is not a word by itself.
    assert!(dict.is_correct("chant"));
    assert!(dict.is_correct("chants"));
    assert!(!dict.is_correct("parl"));
    assert!(!dict.is_correct("hopital"));
    assert!(!dict.suggest("zat", &[]).iter().any(|w| w == "zut"), "NOSUGGEST");
}

#[test]
fn the_dot_that_ends_a_sentence_is_not_part_of_the_word() {
    let dict = Dictionary::parse(LONG_AFF, LONG_DIC).unwrap();
    assert!(marked(&dict, "École. Arbres, etc. D'arbres.").is_empty());
    assert_eq!(marked(&dict, "Arbre arbrz. Arbres."), ["arbrz"]);
}

#[test]
fn numbered_flags_and_aliases() {
    let aff =
        "SET UTF-8\nFLAG num\nAF 2\nAF 101,7\nAF 7\nSFX 101 Y 1\nSFX 101 0 s .\nPFX 7 Y 1\nPFX 7 0 re .\nCOMPOUNDRULE 1\nCOMPOUNDRULE (7)(101)\n";
    let dic = "3\nfaire/1\ndire/2\nfont/7,101\n";
    let dict = Dictionary::parse(aff, dic).unwrap();
    for word in ["faire", "faires", "refaire", "refaires", "redire", "fonts", "refont"] {
        assert!(dict.is_correct(word), "{word}");
    }
    assert!(!dict.is_correct("dires"));
}

#[test]
fn a_circumfix_comes_with_both_halves() {
    let aff = "SET UTF-8\nFLAG long\nCIRCUMFIX X.\nPFX Ge Y 1\nPFX Ge 0 ge/X. .\nSFX Ab Y 2\nSFX Ab 0 t/X. .\nSFX Ab 0 en .\n";
    let dict = Dictionary::parse(aff, "1\nsag/GeAb\n").unwrap();
    assert!(dict.is_correct("gesagt"));
    assert!(dict.is_correct("sagen"));
    assert!(!dict.is_correct("sagt"));
    assert!(!dict.is_correct("gesag"));
}

#[test]
fn a_set_other_than_utf_8_is_refused_unless_the_caller_decoded_it() {
    let aff = "SET ISO8859-1\n";
    assert!(Dictionary::parse(aff, "1\nété\n").is_err());
    assert!(Dictionary::parse_decoded(aff, "1\nété\n").unwrap().is_correct("été"));
}

#[test]
fn a_one_character_flag_dictionary_reads_as_before() {
    let dict = Dictionary::parse("SET UTF-8\nSFX S Y 1\nSFX S 0 s .\n", "1\ncat/S\n").unwrap();
    assert!(dict.is_correct("cats"));
    assert!(!dict.is_correct("catss"));
}

#[test]
fn zero_affixes_and_rules_that_only_strip() {
    let aff = "SET UTF-8\nNEEDAFFIX !\nSFX Z Y 1\nSFX Z 0 0 .\nSFX R Y 1\nSFX R er 0 er\nPFX Q Y 1\nPFX Q 0 0 .\n";
    let dict = Dictionary::parse(aff, "3\nroot/!Z\nparler/R\nbase/!Q\n").unwrap();
    for word in ["root", "parler", "parl", "base"] {
        assert!(dict.is_correct(word), "{word}");
    }
}

#[test]
fn a_second_suffix_comes_through_the_firsts_continuation_flags() {
    let aff = "SET UTF-8\nPFX U Y 1\nPFX U 0 un .\nSFX A Y 1\nSFX A 0 able/BU .\nSFX B Y 1\nSFX B 0 s .\n";
    let dict = Dictionary::parse(aff, "1\nread/A\n").unwrap();
    for word in ["readable", "readables", "unreadable", "unreadables"] {
        assert!(dict.is_correct(word), "{word}");
    }
    for word in ["reads", "unread", "readableable"] {
        assert!(!dict.is_correct(word), "{word}");
    }
}

#[test]
fn a_forbidden_hyphenated_word_is_not_saved_by_its_parts() {
    let dict = Dictionary::parse("SET UTF-8\nFORBIDDENWORD !\n", "3\ncat\ndog\ncat-dog/!\n").unwrap();
    assert!(!dict.is_correct("cat-dog"));
    assert!(dict.is_correct("dog-cat"));
}

#[test]
fn a_dotted_capital_i_keeps_its_suffixes_and_prefixes() {
    let dict = Dictionary::parse("SET UTF-8\nSFX S Y 1\nSFX S 0 s .\n", "1\nİstanbul/S\n").unwrap();
    assert!(dict.is_correct("İstanbul"));
    assert!(dict.is_correct("İstanbuls"));
}

#[test]
fn the_flag_line_is_found_behind_a_byte_order_mark_and_in_lower_case() {
    for first in ["\u{feff}FLAG long", "flag long"] {
        let aff = format!("{first}\nSFX AA Y 1\nSFX AA 0 s .\n");
        assert!(Dictionary::parse(&aff, "1\ncat/AA\n").unwrap().is_correct("cats"), "{first}");
    }
}

#[test]
fn single_suffixes_are_never_cut_off() {
    let aff = format!("SET UTF-8\n{}SFX B Y 1\nSFX B 0 s .\n", "SFX A Y 1\nSFX A 0 s/B .\n".repeat(600));
    assert!(Dictionary::parse(&aff, "1\ncat/B\n").unwrap().is_correct("cats"));
}

#[test]
fn compound_parts_obey_forbidden_and_needaffix() {
    let aff = "SET UTF-8\nFORBIDDENWORD !\nNEEDAFFIX ?\nCOMPOUNDMIN 1\nCOMPOUNDRULE 1\nCOMPOUNDRULE AB\n";
    let dict = Dictionary::parse(aff, "4\ncat/A!\nroot/A?\nox/A\ndog/B\n").unwrap();
    assert!(dict.is_correct("oxdog"));
    assert!(!dict.is_correct("catdog"));
    assert!(!dict.is_correct("rootdog"));
}

#[test]
fn a_plain_entry_keeps_its_rights_beside_a_needaffix_homonym() {
    let aff = "SET UTF-8\nNEEDAFFIX !\nSFX S Y 1\nSFX S 0 s .\n";
    for dic in ["2\ncat\ncat/!S\n", "2\ncat/!S\ncat\n"] {
        let dict = Dictionary::parse(aff, dic).unwrap();
        assert!(dict.is_correct("cat") && dict.is_correct("cats"), "{dic}");
    }
}

#[test]
fn a_cyrillic_or_greek_list_checks_its_own_script() {
    let dict = Dictionary::parse("SET UTF-8\nTRY ивет\n", "2\nпривет\nмир\n").unwrap();
    assert_eq!(marked(&dict, "привет привте hello мир"), ["привте"]);
    assert_eq!(dict.suggest("привте", &[]).first().map(String::as_str), Some("привет"));
    let greek = Dictionary::parse("SET UTF-8\n", "1\nκαλημέρα\n").unwrap();
    assert_eq!(marked(&greek, "καλημέρα καλμέρα привет"), ["καλμέρα"]);
    assert!(!Dictionary::parse("SET UTF-8\n", "1\nनमस्ते\n").unwrap().checks_text());
}

#[test]
fn a_suggestion_is_never_a_word_the_checker_would_mark_wrong() {
    let aff = "SET UTF-8\nFORBIDDENWORD !\nNEEDAFFIX n\nSFX S Y 1\nSFX S 0 s .\n";
    let dict = Dictionary::parse(aff, "4\nbutterfly/!\nbutterflies\nsunflower/nS\nbutterfliy\n").unwrap();
    for typo in ["butterfli", "butterflyy", "sunflowr", "sunflowerr"] {
        for word in dict.suggest(typo, &[]) {
            assert!(dict.is_correct(&word), "{typo}: {word} is offered but marked wrong");
        }
    }
}

#[test]
fn many_prefix_rules_hide_no_later_one() {
    let aff = format!("SET UTF-8\nPFX A Y 300\n{}PFX Q Y 1\nPFX Q 0 un .\nSFX S Y 1\nSFX S 0 s .\n", "PFX A 0 0 .\n".repeat(300));
    assert!(Dictionary::parse(&aff, "1\ndog/QS\n").unwrap().is_correct("undogs"));
}

#[test]
fn decomposed_cyrillic_and_greek_letters_are_composed_and_stray_marks_kept() {
    let dict = Dictionary::parse("SET UTF-8\n", "2\nйод\nмир\n").unwrap();
    assert!(marked(&dict, "и\u{0306}од").is_empty());
    assert_eq!(marked(&dict, "ми\u{0306}р"), ["ми\u{0306}р"]);
    assert_eq!(marked(&dict, "мир\u{0302}"), ["мир\u{0302}"]);
    let greek = Dictionary::parse("SET UTF-8\n", "1\nκαλημέρα\n").unwrap();
    assert!(marked(&greek, "καλημε\u{0301}ρα").is_empty());
}

#[test]
fn a_list_that_opens_with_latin_entries_is_still_cyrillic() {
    let latin: String = (0..1_001).map(|i| format!("usb{i}\n")).collect();
    let cyrillic: String = (0..1_100).map(|i| format!("дом{i}\n")).collect();
    let dic = format!("2102\n{latin}{cyrillic}мир\n");
    let dict = Dictionary::parse("SET UTF-8\n", &dic).unwrap();
    assert_eq!(marked(&dict, "мри"), ["мри"]);
}

#[test]
fn a_crafted_dictionary_cannot_make_one_word_take_millions_of_readings() {
    // `heavy` prefixes that each leave another listed word for 2,000 suffixes to match, then the one
    // prefix that makes `unqqqs` a word. Past the work limit that last one is never reached.
    let accepts = |heavy: usize| {
        let strips: Vec<String> = (0..heavy).map(|i| format!("z{i}")).collect();
        let prefixes: String = strips.iter().map(|s| format!("PFX A {s} 0 .\n")).collect();
        let suffixes = "SFX B 0 0 .\n".repeat(2_000);
        let aff = format!("SET UTF-8\nPFX A Y {heavy}\n{prefixes}PFX Q Y 1\nPFX Q 0 un .\nSFX B Y 2000\n{suffixes}SFX S Y 1\nSFX S 0 s .\n");
        let words: String = strips.iter().map(|s| format!("{s}unqqqs\n")).collect();
        Dictionary::parse(&aff, &format!("{}\n{words}qqq/QS\n", heavy + 1)).unwrap().is_correct("unqqqs")
    };
    assert!(accepts(10));
    assert!(!accepts(2_000));
}
