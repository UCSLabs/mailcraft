// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #3703: a birthday's field shows and takes a day without a year.

use mailcraft_model::Contact;
use mailcraft_time::Date;

use super::{birthday_hint, editable_birthday, parse_birthday};
use crate::i18n::{Lang, RestoreLanguage, set_current, set_region};

fn day(year: i32, month: u8, day: u8) -> Date {
    Date::new(year, month, day).unwrap()
}

#[test]
fn a_birthday_without_a_year_is_shown_and_read_in_the_languages_order() {
    let _language = RestoreLanguage::hold();
    set_region(None);
    let none = Contact::NO_BIRTH_YEAR;
    for (lang, shown) in [(Lang::English, "4/12"), (Lang::German, "12.04"), (Lang::Hungarian, "04. 12"), (Lang::Japanese, "04/12")] {
        set_current(lang);
        assert_eq!(editable_birthday(day(none, 4, 12)), shown, "{lang:?}");
    }
    for lang in Lang::ALL {
        set_current(lang);
        for d in [day(none, 4, 12), day(none, 2, 29), day(none, 12, 31), day(1985, 4, 12)] {
            let shown = editable_birthday(d);
            assert_eq!((parse_birthday(&shown), shown.contains("1604")), (Some(d), false), "{lang:?}: {shown}");
        }
    }
    // What the empty field says to type is taken, with the year in brackets and without.
    for (lang, hint) in [(Lang::English, "MM/DD(/YYYY)"), (Lang::German, "DD.MM(.YYYY)"), (Lang::Japanese, "(YYYY/)MM/DD")] {
        set_current(lang);
        assert_eq!(birthday_hint(), hint, "{lang:?}");
    }
    for lang in Lang::ALL {
        set_current(lang);
        let typed = birthday_hint().replace("MM", "04").replace("DD", "12").replace("YYYY", "1985");
        let (start, end) = (typed.find('(').unwrap(), typed.find(')').unwrap());
        let alone = format!("{}{}", &typed[..start], &typed[end + 1..]);
        assert_eq!(parse_birthday(&alone), Some(day(none, 4, 12)), "{lang:?}: {alone}");
        assert_eq!(parse_birthday(&typed.replace(['(', ')'], "")), Some(day(1985, 4, 12)), "{lang:?}: {typed}");
    }
    set_current(Lang::English);
    for text in
        ["", "4", "4/", "13/12", "4/31", "4/1985", "1985/4", "004/12", "4/12/85", "April 12", "3 May 12", "12 April 05", "4/12/１９８５", "4/12/١٩٨٥"]
    {
        assert_eq!(parse_birthday(text), None, "{text:?}");
    }
    assert_eq!(parse_birthday(&format!("4/12{}", " ".repeat(40))), None);
}
