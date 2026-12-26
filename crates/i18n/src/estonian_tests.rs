// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Estonian: its name in the picker, its locale, plural rule, and date conventions.
use crate::Lang;
use crate::date::{Day, long, numeric, time};
use crate::plural::Rule;

#[test]
fn estonian_is_offered_by_its_own_name_and_chosen_for_its_locales() {
    assert!(Lang::available().contains(&Lang::Estonian));
    assert_eq!(Lang::Estonian.code(), "et");
    assert_eq!(Lang::Estonian.native_name(), "Eesti");
    assert_eq!(Lang::Estonian.picker_name(), "Eesti (eelvaade)");
    assert_eq!(Lang::from_pref("auto", Some("et_EE.UTF-8")), Lang::Estonian);
    assert_eq!(Lang::from_pref("auto", Some("et-EE")), Lang::Estonian);
    assert_eq!(Lang::from_pref("auto", Some("et")), Lang::Estonian);
    assert_eq!(Lang::from_pref("et", None), Lang::Estonian);
}

#[test]
fn estonian_plurals_and_dates() {
    let et = Rule::from_header("nplurals=2; plural=(n != 1);");
    assert_eq!(et, Rule::NotOne);
    assert_eq!((et.index(0), et.index(1), et.index(2)), (1, 0, 1));
    assert_eq!(Lang::Estonian.tn(0, "{n} message", "{n} messages"), "{n} sõnumit");
    assert_eq!(Lang::Estonian.tn(1, "{n} message", "{n} messages"), "{n} sõnum");
    assert_eq!(Lang::Estonian.tn(5, "{n} message", "{n} messages"), "{n} sõnumit");

    const SUN: Day = Day { year: 2026, month: 10, day: 11, weekday: 6 };
    const OLD: Day = Day { year: 2025, month: 10, day: 3, weekday: 4 };
    let c = Lang::Estonian.conventions();
    assert_eq!((c.twelve_hour, c.week_start, c.pad_numeric, c.day_first), (false, 0, true, true));
    let lang = Lang::Estonian;
    assert_eq!(
        (long(&lang, SUN), numeric(&lang, OLD), time(&lang, 21, 5, false)),
        ("pühapäev, 11. oktoober 2026".into(), "03.10.2025".into(), "21:05".into())
    );
}
