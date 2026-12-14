// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Russian: its name in the picker, its locale, plural rule, and date conventions.
use crate::Lang;
use crate::date::{Day, duration, long, month_year, numeric, time};
use crate::plural::Rule;

#[test]
fn russian_is_offered_by_its_own_name_and_chosen_for_its_locales() {
    if cfg!(target_arch = "wasm32") {
        return;
    }
    assert!(Lang::available().contains(&Lang::Russian));
    assert_eq!(Lang::Russian.picker_name(), "Русский (предварительная версия)");
    assert_eq!(Lang::from_code("ru-RU"), Some(Lang::Russian));
    assert_eq!(Lang::from_pref("auto", Some("ru_RU.UTF-8")), Lang::Russian);
    assert_eq!(Lang::from_pref("ru", None), Lang::Russian);
}

/// 1, 21, 101 take one form; 2 to 4, 22 to 24 another; the rest, 11 to 14 among them, the third.
/// Not Polish's rule: Polish says 21 with the third form.
#[test]
fn russian_has_three_plural_forms() {
    let ru = Rule::from_header("nplurals=3; plural=(n%10==1 && n%100!=11 ? 0 : n%10>=2 && n%10<=4 && (n%100<10 || n%100>=20) ? 1 : 2);");
    assert_eq!(ru, Rule::Slavic);
    assert_eq!(ru.forms(), 3);
    let forms: Vec<usize> = [0, 1, 2, 4, 5, 11, 12, 14, 21, 22, 25, 101, 111, 112].iter().map(|n| ru.index(*n)).collect();
    assert_eq!(forms, [2, 0, 1, 1, 2, 2, 2, 2, 0, 1, 2, 0, 2, 2]);
    assert_eq!(duration(&Lang::Russian, 1), "1 минута");
    assert_eq!(
        (duration(&Lang::Russian, 2), duration(&Lang::Russian, 5), duration(&Lang::Russian, 21)),
        ("2 минуты".into(), "5 минут".into(), "21 минута".into())
    );
}

#[test]
fn russian_writes_dates_its_own_way() {
    const SUN: Day = Day { year: 2026, month: 10, day: 11, weekday: 6 };
    const OLD: Day = Day { year: 2025, month: 10, day: 3, weekday: 4 };
    let c = Lang::Russian.conventions();
    assert_eq!((c.twelve_hour, c.week_start, c.pad_numeric, c.day_first), (false, 0, true, true));
    let lang = Lang::Russian;
    // The month in a date is in the genitive.
    assert_eq!(
        (long(&lang, SUN), numeric(&lang, OLD), time(&lang, 21, 5, false)),
        ("воскресенье, 11 октября 2026 г.".into(), "03.10.2025".into(), "21:05".into())
    );
    // Standing alone, in the nominative.
    assert_eq!(month_year(&lang, 2026, 10), "Октябрь 2026 г.");
}

/// A count in a context: the unit after the repeat editor's number field takes the form the
/// number asks for, apart from the same English word elsewhere.
#[test]
fn a_count_in_a_context() {
    const AFTER: &str = "repeat interval, after its number";
    let forms: Vec<&str> = [1, 2, 5, 21].iter().map(|n| Lang::Russian.tcn(AFTER, *n, "week", "weeks")).collect();
    assert_eq!(forms, ["неделю", "недели", "недель", "неделю"]);
    assert_eq!(Lang::English.tcn(AFTER, 1, "week", "weeks"), "week");
    assert_eq!(Lang::English.tcn(AFTER, 2, "week", "weeks"), "weeks");
    // Without the entry in that context, English: never another entry's translation.
    assert_eq!(Lang::Russian.tcn("no such context", 2, "week", "weeks"), "weeks");
}

/// A count in the window agrees with its number (`21 изображение`, `3 изображения`), rather
/// than standing apart after a colon.
#[test]
fn counts_in_the_window() {
    let one = "{n} picture couldn't be downloaded.";
    let other = "{n} pictures couldn't be downloaded.";
    let forms: Vec<&str> = [1, 3, 5, 21].iter().map(|n| Lang::Russian.tn(*n, one, other)).collect();
    assert_eq!(
        forms,
        [
            "Не удалось скачать {n} изображение.",
            "Не удалось скачать {n} изображения.",
            "Не удалось скачать {n} изображений.",
            "Не удалось скачать {n} изображение.",
        ]
    );
    assert_eq!(Lang::English.tn(1, one, other), one);
    let new: Vec<&str> = [1, 2].iter().map(|n| Lang::Russian.tn(*n, "Done: {n} new", "Done: {n} new")).collect();
    assert_eq!(new, ["Готово: {n} новое", "Готово: {n} новых"]);
}

/// A month on its own is the one a calendar's title names (`Октябрь 2026`), not the one a date
/// says (`11 октября`); a narrow column of a month heads its day in two letters, not the first
/// one (`П В С Ч П С В` would say Monday and Friday alike).
#[test]
fn a_month_alone_and_narrow_weekdays() {
    use crate::date::{month_alone, month_name, month_year, weekday_narrow};
    let ru = Lang::Russian;
    assert_eq!(month_year(&ru, 2026, 10), "Октябрь 2026 г.");
    assert_eq!((month_alone(&ru, 10), month_name(&ru, 10)), ("Октябрь", "октября"));
    let narrow: Vec<String> = (0..7).map(|d| weekday_narrow(&ru, d)).collect();
    assert_eq!(narrow, ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"]);
    // English is as it was: the month's one name, the short day's first letter.
    assert_eq!(month_year(&Lang::English, 2026, 10), "October 2026");
    let english: Vec<String> = (0..7).map(|d| weekday_narrow(&Lang::English, d)).collect();
    assert_eq!(english, ["M", "T", "W", "T", "F", "S", "S"]);
    assert_eq!((month_alone(&ru, 0), weekday_narrow(&ru, 7)), ("", String::new()));
}
