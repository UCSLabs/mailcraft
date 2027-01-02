// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Catalan: its name in the picker, its locale, plural rule, and dates. Dates are day first with
//! leading zeros (*03/10/2025*) and the 24-hour clock; the weekday and month names are written in
//! lower case. The long date has no preposition before the month yet (*diumenge, 11 octubre
//! 2026*): «de»/«d'» before it, elided before a vowel, is left for a follow-up.
use crate::Lang;
use crate::date::{Day, long, month_year, numeric, time};
use crate::plural::Rule;

#[test]
fn catalan_is_offered_by_its_own_name_and_chosen_for_its_locales() {
    assert!(Lang::available().contains(&Lang::Catalan));
    assert_eq!(Lang::Catalan.picker_name(), "Català (versió preliminar)");
    assert_eq!(Lang::from_pref("auto", Some("ca_ES.UTF-8")), Lang::Catalan);
    assert_eq!(Lang::from_pref("auto", Some("ca-AD")), Lang::Catalan);
    assert_eq!(Lang::from_pref("ca", None), Lang::Catalan);
}

#[test]
fn catalan_plurals_and_dates() {
    let ca = Rule::from_header("nplurals=2; plural=(n != 1);");
    assert_eq!(ca, Rule::NotOne);
    assert_eq!(Lang::Catalan.tn(1, "{n} message", "{n} messages"), "{n} missatge");
    assert_eq!(Lang::Catalan.tn(5, "{n} message", "{n} messages"), "{n} missatges");

    const SUN: Day = Day { year: 2026, month: 10, day: 11, weekday: 6 };
    const OLD: Day = Day { year: 2025, month: 10, day: 3, weekday: 4 };
    let c = Lang::Catalan.conventions();
    assert_eq!((c.twelve_hour, c.week_start, c.pad_numeric, c.day_first), (false, 0, true, true));
    let lang = Lang::Catalan;
    assert_eq!(
        (long(&lang, SUN), numeric(&lang, OLD), time(&lang, 21, 5, false)),
        ("diumenge, 11 octubre 2026".into(), "03/10/2025".into(), "21:05".into())
    );
    assert_eq!(month_year(&lang, 2026, 10), "octubre 2026");
    assert_eq!(lang.t("{month} {first} – {last}, {year}"), "{first} – {last} {month} {year}");
}
