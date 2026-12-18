// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A repeating event's rule in words, in a language whose words agree with each other.
use mailcraft_i18n::Lang;
use mailcraft_time::{Date, Weekday};

use super::{Freq, Recurrence};

fn d(y: i32, m: u8, day: u8) -> Date {
    Date::new(y, m, day).unwrap()
}

#[test]
fn a_rule_in_russian() {
    let ru = Lang::Russian;
    let start = d(2026, 10, 13);
    let say = |r: Recurrence| r.describe_in(ru, start);
    assert_eq!(say(Recurrence::every(Freq::Daily)), "Каждый день");
    assert_eq!(say(Recurrence { interval: 2, ..Recurrence::every(Freq::Daily) }), "Каждые 2 дня");
    assert_eq!(say(Recurrence { interval: 21, ..Recurrence::every(Freq::Daily) }), "Каждый 21 день");
    assert_eq!(
        say(Recurrence { interval: 2, by_day: vec![Weekday::Wed, Weekday::Mon], ..Recurrence::every(Freq::Weekly) }),
        "Каждые 2 недели по понедельникам, по средам"
    );
    assert_eq!(say(Recurrence { count: Some(10), ..Recurrence::every(Freq::Weekly) }), "Каждую неделю по вторникам, 10 раз");
    assert_eq!(say(Recurrence { nth: Some(2), ..Recurrence::every(Freq::Monthly) }), "Каждый месяц во второй вторник");
    assert_eq!(
        say(Recurrence { nth: Some(-1), by_day: vec![Weekday::Wed], ..Recurrence::every(Freq::Yearly) }),
        "Каждый год в последнюю среду октября"
    );
    assert_eq!(say(Recurrence::every(Freq::Monthly)), "Каждый месяц 13-го числа");
    assert_eq!(say(Recurrence { until: Some(d(2030, 1, 1)), ..Recurrence::every(Freq::Yearly) }), "Каждый год 13 октября, до 1 янв. 2030 г.");
}

/// English is the rule's own words, as commands, the CLI and agents have always had them.
#[test]
fn english_is_as_it_was() {
    let start = d(2026, 10, 13);
    let r = Recurrence { interval: 3, nth: Some(-1), ..Recurrence::every(Freq::Monthly) };
    assert_eq!(r.describe_in(Lang::English, start), r.describe(start));
    assert_eq!(r.describe(start), "Every 3 months on the last Tuesday");
}
