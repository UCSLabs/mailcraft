// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Latvian: its name in the picker, its locale, plural rule, and date conventions.
use crate::Lang;
use crate::date::{Day, long, numeric, time};
use crate::plural::Rule;

#[test]
fn latvian_is_offered_by_its_own_name_and_chosen_for_its_locales() {
    if cfg!(target_arch = "wasm32") {
        return;
    }
    assert!(Lang::available().contains(&Lang::Latvian));
    assert_eq!(Lang::Latvian.picker_name(), "Latviešu (priekšskatījums)");
    assert_eq!(Lang::from_pref("auto", Some("lv_LV.UTF-8")), Lang::Latvian);
    assert_eq!(Lang::from_pref("auto", Some("lv-LV")), Lang::Latvian);
    assert_eq!(Lang::from_pref("lv", None), Lang::Latvian);
    assert_eq!(Lang::from_code("lv-LV"), Some(Lang::Latvian));
}

#[test]
fn latvian_has_three_plural_forms() {
    let lv = Rule::from_header("nplurals=3; plural=(n%10==1 && n%100!=11 ? 0 : n != 0 ? 1 : 2);");
    assert_eq!(lv, Rule::Latvian);
    let forms: Vec<usize> = [0, 1, 2, 5, 10, 11, 12, 20, 21, 22, 101, 111, 1000, 1001].iter().map(|n| lv.index(*n)).collect();
    assert_eq!(forms, [2, 0, 1, 1, 1, 1, 1, 1, 0, 1, 0, 1, 1, 0]);
    assert_eq!(lv.forms(), 3);
    assert_eq!(Lang::Latvian.tn(1, "{n} message", "{n} messages"), "{n} vēstule");
    assert_eq!(Lang::Latvian.tn(21, "{n} message", "{n} messages"), "{n} vēstule");
    assert_eq!(Lang::Latvian.tn(2, "{n} message", "{n} messages"), "{n} vēstules");
    assert_eq!(Lang::Latvian.tn(11, "{n} message", "{n} messages"), "{n} vēstules");
    assert_eq!(Lang::Latvian.tn(0, "{n} message", "{n} messages"), "{n} vēstuļu");
}

#[test]
fn latvian_writes_dates_its_own_way() {
    const SUN: Day = Day { year: 2026, month: 10, day: 11, weekday: 6 };
    const OLD: Day = Day { year: 2025, month: 10, day: 3, weekday: 4 };
    let c = Lang::Latvian.conventions();
    assert_eq!((c.twelve_hour, c.week_start, c.pad_numeric, c.day_first), (false, 0, true, true));
    let lang = Lang::Latvian;
    assert_eq!(
        (long(&lang, SUN), numeric(&lang, OLD), time(&lang, 21, 5, false)),
        ("svētdiena, 2026. gada 11. oktobris".into(), "03.10.2025.".into(), "21:05".into())
    );
    assert_eq!(time(&lang, 9, 5, false), "09:05");
}
