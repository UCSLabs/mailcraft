// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The built-in list takes room in memory once read, so it is read for words alone (#3547). A test
//! program of its own: the list, once read, stays read for every test beside it.

use mailcraft_spell::{BuiltIn, EN_US_TAG, HostChecker, en_us_is_read};

#[test]
fn the_built_in_list_is_read_for_words_and_not_before() {
    assert!(!BuiltIn.locales().is_empty());
    assert_eq!(BuiltIn.check(EN_US_TAG, ""), Some(Vec::new()));
    assert_eq!(BuiltIn.check(EN_US_TAG, " \n\u{fffc} ..."), Some(Vec::new()));
    assert_eq!(BuiltIn.check("it-IT", "parola"), None);
    assert!(BuiltIn.suggest("it-IT", "parola").is_empty());
    assert!(!en_us_is_read());

    let wrong = BuiltIn.check(EN_US_TAG, "teh cat").unwrap_or_default();
    assert_eq!(wrong.iter().map(|w| (w.start, w.end)).collect::<Vec<_>>(), [(0, 3)]);
    assert!(en_us_is_read());
}
