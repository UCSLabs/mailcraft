// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Bulgarian: its name in the picker, its locale, plural rule, date conventions, and contexts.
use crate::Lang;
use crate::date::{Day, duration, long, numeric, time};
use crate::plural::Rule;

#[test]
fn bulgarian_is_offered_by_its_own_name_and_chosen_for_its_locales() {
    assert!(Lang::available().contains(&Lang::Bulgarian));
    assert_eq!(Lang::Bulgarian.picker_name(), "Български (предварителен преглед)");
    assert_eq!(Lang::from_pref("auto", Some("bg_BG.UTF-8")), Lang::Bulgarian);
    assert_eq!(Lang::from_pref("auto", Some("bg-BG")), Lang::Bulgarian);
    assert_eq!(Lang::from_pref("bg", None), Lang::Bulgarian);
}

#[test]
fn bulgarian_plurals_dates_and_contexts() {
    let bg = Rule::from_header("nplurals=2; plural=(n != 1);");
    assert_eq!(bg, Rule::NotOne);
    assert_eq!((bg.index(0), bg.index(1), bg.index(2), bg.index(5)), (1, 0, 1, 1));
    assert_eq!(Lang::Bulgarian.tn(0, "{n} message", "{n} messages"), "{n} съобщения");
    assert_eq!(Lang::Bulgarian.tn(1, "{n} message", "{n} messages"), "{n} съобщение");
    assert_eq!(Lang::Bulgarian.tn(2, "{n} message", "{n} messages"), "{n} съобщения");
    assert_eq!(Lang::Bulgarian.tn(5, "{n} message", "{n} messages"), "{n} съобщения");

    const SUN: Day = Day { year: 2026, month: 10, day: 11, weekday: 6 };
    const OLD: Day = Day { year: 2025, month: 10, day: 3, weekday: 4 };
    let c = Lang::Bulgarian.conventions();
    assert_eq!((c.twelve_hour, c.week_start, c.pad_numeric, c.day_first), (false, 0, true, true));
    let lang = Lang::Bulgarian;
    assert_eq!(
        (long(&lang, SUN), numeric(&lang, OLD), time(&lang, 21, 5, false), duration(&lang, 90)),
        ("неделя, 11 октомври 2026 г.".into(), "03.10.2025".into(), "21:05".into(), "1,5 часа".into())
    );
    assert_eq!((Lang::Bulgarian.t("Archive"), Lang::Bulgarian.folder("Archive")), ("Архивирай", "Архив"));
}
