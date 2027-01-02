// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Series with a count are not walked from their first day: the answer is the same, found at once.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use mailcraft_time::{Date, Weekday};

use crate::{EndNotFound, Freq, Recurrence};

fn d(y: i32, m: u8, day: u8) -> Date {
    Date::new(y, m, day).unwrap()
}

fn rules() -> Vec<Recurrence> {
    let mut out = Vec::new();
    for freq in [Freq::Daily, Freq::Weekly, Freq::Monthly, Freq::Yearly] {
        for interval in [1, 2, 3] {
            for (by_day, nth) in [
                (vec![], None),
                (vec![Weekday::Mon, Weekday::Fri], None),
                (vec![Weekday::Wed], Some(2)),
                (vec![Weekday::Wed, Weekday::Sun, Weekday::Wed], Some(-1)),
                (vec![Weekday::Fri], Some(5)),
            ] {
                out.push(Recurrence { freq, interval, by_day, nth, count: Some(150), ..Default::default() });
            }
        }
    }
    out
}

#[test]
fn a_count_series_gives_the_same_days_as_walking_from_the_start() {
    let start = d(2020, 2, 29);
    for rule in rules() {
        let all = rule.dates(start, start, d(2200, 1, 1), &[]);
        assert!(all.len() <= 150);
        for from in [d(2020, 3, 1), d(2021, 6, 15), d(2024, 2, 29), d(2030, 1, 1), d(2035, 7, 7), d(2100, 1, 1), d(2150, 1, 1)] {
            let to = from.add_days(400);
            let expected: Vec<Date> = all.iter().copied().filter(|day| *day >= from && *day <= to).collect();
            assert_eq!(rule.dates(start, from, to, &[]), expected, "{rule:?} from {from:?}");
        }
    }
}

#[test]
fn a_huge_count_far_in_the_past_costs_almost_nothing() {
    let rule = Recurrence { freq: Freq::Daily, interval: 1, count: Some(4_000_000_000), ..Default::default() };
    let started = Instant::now();
    for _ in 0..2_000 {
        assert!(!rule.dates(d(1970, 1, 1), d(2026, 10, 1), d(2026, 10, 31), &[]).is_empty());
    }
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
}

#[test]
fn the_last_of_a_count_is_the_one_that_walking_comes_to() {
    // (A leap day, the 31st, the end of a week.)
    for start in [d(2020, 2, 29), d(2026, 1, 31), d(2026, 10, 18)] {
        for rule in rules() {
            for (skip_short_months, start_counts) in [(false, false), (true, false), (false, true), (true, true)] {
                let rule = Recurrence { skip_short_months, start_counts, count: None, ..rule.clone() };
                let all = Recurrence { count: Some(60), ..rule.clone() }.dates(start, start, d(9999, 1, 1), &[]);
                for count in [0, 1, 2, 3, 7, 8, 9, 30, 59, 60] {
                    let days = all.get(..count).unwrap_or(&all);
                    // (None skipped, the last three, all but the first, every one, and one that isn't its day.)
                    for skipped in
                        [&[][..], days.get(days.len().saturating_sub(3)..).unwrap(), days.get(1..).unwrap_or_default(), days, &[d(1999, 1, 1)]]
                    {
                        let expected = days.iter().rev().find(|day| !skipped.contains(day)).copied();
                        let last = rule.last_of(start, count as u32, &skipped.iter().copied().collect(), &mut 100_000);
                        assert_eq!(last, Ok(expected), "{count} of {rule:?} from {start:?}, without {skipped:?}");
                    }
                }
                // However many, the work is bounded, and no end is named that wasn't found.
                let mut steps = 100;
                let last = rule.last_of(start, u32::MAX, &HashSet::new(), &mut steps);
                assert!(steps >= 0 && (steps > 0 || last == Err(EndNotFound)), "{rule:?}: {last:?}");
            }
        }
    }
}

/// Said in one way, a rule has the days it had, and two ways to say the same are one.
#[test]
fn a_rule_said_plainly_has_the_same_days() {
    for start in [d(2020, 2, 29), d(2026, 1, 31), d(2026, 10, 18)] {
        for rule in rules() {
            for (skip_short_months, start_counts, week_start) in [(false, false, Weekday::Mon), (true, true, Weekday::Sun)] {
                let rule = Recurrence { skip_short_months, start_counts, week_start, ..rule.clone() };
                let plain = rule.plain(start);
                assert_eq!(plain.dates(start, start, d(2060, 1, 1), &[]), rule.dates(start, start, d(2060, 1, 1), &[]), "{rule:?}, {plain:?}");
                assert_eq!(plain.plain(start), plain);
            }
        }
    }
    let thursday = d(2026, 10, 15);
    let weekly = Recurrence::every(Freq::Weekly);
    let named = Recurrence { by_day: vec![Weekday::Thu], week_start: Weekday::Sun, start_counts: true, ..weekly.clone() };
    assert_eq!(weekly.plain(thursday), named.plain(thursday));
    let working = vec![Weekday::Mon, Weekday::Tue, Weekday::Wed, Weekday::Thu, Weekday::Fri];
    let by_day = Recurrence { by_day: working.clone(), ..Recurrence::every(Freq::Daily) };
    assert_eq!(by_day.plain(thursday), Recurrence { by_day: working, ..weekly.clone() }.plain(thursday));
    assert_ne!(weekly.plain(thursday), Recurrence::every(Freq::Monthly).plain(thursday));
}

#[test]
fn many_excluded_days_are_cheap() {
    let rule = Recurrence { freq: Freq::Daily, interval: 1, ..Default::default() };
    let excluded: Vec<Date> = (0..5_000).map(|i| d(2000, 1, 1).add_days(i)).collect();
    let started = Instant::now();
    for _ in 0..200 {
        rule.dates(d(2000, 1, 1), d(2000, 1, 1), d(2020, 1, 1), &excluded);
    }
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}

/// The last occurrence stays the last, by its number: however many there are, and however far apart.
#[test]
fn the_end_of_a_moved_series_is_found_by_counting() {
    let ends = |rule: &Recurrence, from, until, to| Recurrence { until: Some(until), ..rule.clone() }.until_moved(from, rule, to);
    let monthly = Recurrence::every(Freq::Monthly);
    // More than one answer of `dates` holds.
    assert_eq!(ends(&monthly, d(2026, 1, 1), d(2200, 1, 1), d(2026, 1, 2)), Some(d(2200, 1, 2)));
    // Every other month that has a fifth Friday.
    let fifth = Recurrence { interval: 2, by_day: vec![Weekday::Fri], nth: Some(5), ..monthly.clone() };
    assert_eq!(ends(&fifth, d(2026, 1, 30), d(2026, 7, 29), d(2025, 10, 31)), Some(d(2026, 10, 30)));
    // No end, as some programs write it.
    assert_eq!(ends(&monthly, d(2026, 1, 2), d(9999, 12, 31), d(2026, 1, 1)), Some(d(9999, 12, 30)));
    // Named weekdays are not evenly apart; one that goes by others now has no such end.
    let named = |days: &[Weekday]| Recurrence { by_day: days.to_vec(), ..Recurrence::every(Freq::Weekly) };
    let both = named(&[Weekday::Mon, Weekday::Wed]);
    assert_eq!(ends(&both, d(2026, 11, 2), d(2026, 11, 30), d(2026, 11, 4)), Some(d(2026, 12, 2)));
    assert_eq!(ends(&both, d(2026, 11, 4), d(2026, 12, 2), d(2026, 11, 2)), Some(d(2026, 11, 30)));
    // (Ten of them, not as many days later.)
    assert_eq!(ends(&both, d(2026, 11, 2), d(2026, 12, 2), d(2026, 11, 4)), Some(d(2026, 12, 7)));
    let until = Recurrence { until: Some(d(2026, 11, 30)), ..both };
    assert_eq!(until.until_moved(d(2026, 11, 2), &named(&[Weekday::Tue, Weekday::Fri]), d(2026, 11, 3)), None);
    // Before its own start there is nothing to count.
    assert_eq!(ends(&monthly, d(2026, 1, 2), d(2025, 12, 1), d(2026, 1, 3)), Some(d(2025, 12, 2)));
}

/// Every day of a series is what `dates` answers, as far as that goes.
#[test]
fn every_day_of_a_series_is_a_day_dates_answers() {
    for rule in rules() {
        let endless = Recurrence { count: None, ..rule };
        let start = d(2026, 1, 31);
        let known = endless.dates(start, start, d(2060, 1, 1), &[]);
        assert_eq!(endless.days(start).take(known.len()).collect::<Vec<_>>(), known, "{endless:?}");
        assert!(endless.days(d(9998, 5, 1)).all(|day| day >= d(9998, 5, 1)), "{endless:?}");
    }
}

/// A mailbox written before a rule could say how it counts its days has them as it did, and a rule
/// that has nothing to say of it is written as it was then.
#[test]
fn a_rule_saved_before_it_said_how_it_counts_is_as_it_was() {
    let old = r#"{"freq":"monthly","interval":1,"byDay":[]}"#;
    let rule: Recurrence = serde_json::from_str(old).unwrap();
    assert_eq!(rule, Recurrence::every(Freq::Monthly));
    let on = [d(2027, 1, 31), d(2027, 2, 28), d(2027, 3, 31)];
    assert_eq!(rule.dates(d(2027, 1, 31), d(2027, 1, 1), d(2027, 3, 31), &[]), on);
    let written = serde_json::to_value(&rule).unwrap();
    for key in ["skipShortMonths", "weekStart", "startCounts"] {
        assert!(written.get(key).is_none(), "{written}");
    }
    let counted = Recurrence { skip_short_months: true, week_start: Weekday::Sun, start_counts: true, ..rule };
    let written = serde_json::to_string(&counted).unwrap();
    assert_eq!(serde_json::from_str::<Recurrence>(&written).unwrap(), counted, "{written}");
}

/// However far into a series the calendar looks, and however the rule counts its days, they are
/// those of the walk from its start.
#[test]
fn a_series_that_counts_as_a_calendar_document_does_is_the_same_from_anywhere() {
    for start in [d(2020, 1, 31), d(2020, 2, 29), d(2020, 1, 7)] {
        for rule in rules() {
            for week_start in [Weekday::Mon, Weekday::Sun, Weekday::Thu] {
                let rule = Recurrence { skip_short_months: true, week_start, start_counts: true, ..rule.clone() };
                let all = rule.dates(start, start, d(2150, 1, 1), &[]);
                assert_eq!(all.first(), Some(&start), "{rule:?}");
                assert!(all.len() <= 150 && all.is_sorted_by(|a, b| a < b), "{rule:?}");
                for from in [d(2020, 3, 1), d(2024, 2, 29), d(2035, 7, 7)] {
                    let to = from.add_days(400);
                    let expected: Vec<Date> = all.iter().copied().filter(|day| *day >= from && *day <= to).collect();
                    assert_eq!(rule.dates(start, from, to, &[]), expected, "{rule:?} from {from:?}");
                }
            }
        }
    }
}

/// Every day, but only on some days of the week, a number of times: also far from its start, further
/// than the periods are walked.
#[test]
fn a_counted_daily_rule_on_some_days_goes_on_however_far_its_start_is() {
    let start = d(1960, 1, 4);
    let mondays = Recurrence { by_day: vec![Weekday::Mon], count: Some(3_495), ..Recurrence::every(Freq::Daily) };
    assert_eq!(mondays.dates(start, d(2026, 12, 16), d(9999, 12, 31), &[]), [d(2026, 12, 21)]);
    assert!(mondays.dates(start, d(2026, 12, 22), d(9999, 12, 31), &[]).is_empty());
    for interval in [1, 2, 3, 7] {
        for start in [d(2020, 1, 6), d(2020, 1, 8)] {
            for start_counts in [false, true] {
                let days = vec![Weekday::Mon, Weekday::Thu];
                let rule = Recurrence { interval, by_day: days, count: Some(150), start_counts, ..Recurrence::every(Freq::Daily) };
                let all = rule.dates(start, start, d(2040, 1, 1), &[]);
                for late in (0..900).step_by(37) {
                    let from = start.add_days(late);
                    let expected: Vec<Date> = all.iter().copied().filter(|day| *day >= from).collect();
                    assert_eq!(rule.dates(start, from, d(2040, 1, 1), &[]), expected, "{rule:?} from {from:?}");
                }
            }
        }
    }
}

/// By a last day, as by a count: the one that walking comes to, and none when the work runs out.
#[test]
fn the_last_up_to_a_day_is_the_one_that_walking_comes_to() {
    for start in [d(2020, 2, 29), d(2026, 1, 31), d(2026, 10, 18)] {
        for rule in rules() {
            for (skip_short_months, start_counts, week_start) in [(false, false, Weekday::Mon), (true, true, Weekday::Sun)] {
                let rule = Recurrence { skip_short_months, start_counts, week_start, count: None, ..rule.clone() };
                for until in [start.add_days(-1), start, start.add_days(1), start.add_days(40), start.add_days(700)] {
                    let days = rule.dates(start, start, until, &[]);
                    for skipped in [&[][..], days.get(days.len().saturating_sub(3)..).unwrap(), days.get(1..).unwrap_or_default(), &days] {
                        let expected = days.iter().rev().find(|day| !skipped.contains(day)).copied();
                        let last = rule.last_by(start, until, &skipped.iter().copied().collect(), &mut 100_000);
                        assert_eq!(last, Ok(expected), "{rule:?} from {start:?} to {until:?}, without {skipped:?}");
                    }
                }
            }
        }
    }
    let never = Recurrence { interval: 7, by_day: vec![Weekday::Mon], ..Recurrence::every(Freq::Daily) };
    assert_eq!(never.last_by(d(2026, 10, 15), d(9999, 12, 31), &HashSet::new(), &mut 100), Err(EndNotFound));
}

/// More months than are looked at: that is no end.
#[test]
fn a_count_past_what_is_looked_at_has_no_end_that_was_found() {
    let rule = Recurrence { skip_short_months: true, ..Recurrence::every(Freq::Monthly) };
    let last = |count| rule.last_of(d(2026, 1, 31), count, &HashSet::new(), &mut 1_000_000);
    assert_eq!(last(30_000), Err(EndNotFound));
    assert_eq!(last(8), Ok(Some(d(2027, 1, 31))));
}

/// The first that isn't skipped is the one that walking comes to, and none when there is none.
#[test]
fn the_first_that_is_not_skipped_is_the_one_that_walking_comes_to() {
    for start in [d(2020, 2, 29), d(2026, 1, 31), d(2026, 10, 18)] {
        for rule in rules() {
            for (skip_short_months, start_counts, count) in [(false, false, None), (true, true, Some(6)), (false, true, Some(1))] {
                let rule = Recurrence { skip_short_months, start_counts, count, ..rule.clone() };
                let days = rule.dates(start, start, d(2200, 1, 1), &[]);
                for many in [0, 1, 5, 6] {
                    let skipped: HashSet<Date> = days.iter().take(many).copied().chain([start]).collect();
                    let expected = days.iter().find(|day| !skipped.contains(day)).copied();
                    // (Walked to 2200 only: one after that is as good as none here.)
                    let first = rule.first_after(start, &skipped, &mut 100_000).filter(|day| *day <= d(2200, 1, 1));
                    assert_eq!(first, expected, "{rule:?} from {start:?}, {many}");
                }
            }
        }
    }
    let never = Recurrence { interval: 7, by_day: vec![Weekday::Mon], start_counts: true, ..Recurrence::every(Freq::Daily) };
    let mut steps = 100;
    assert_eq!((never.first_after(d(2026, 10, 15), &[d(2026, 10, 15)].into(), &mut steps), steps), (None, 0));
}
