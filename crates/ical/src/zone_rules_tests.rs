// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The rules by which a file says when a zone changes its clocks (#3673): a weekday in a week of
//! days is read, and a zone with a rule that can't be read is the one of its name.

use mailcraft_time::{Date, DateTime, Zone};

use crate::{IcsFile, parse};

fn at(y: i32, m: u8, day: u8, h: u8, min: u8) -> DateTime {
    DateTime::new(Date::new(y, m, day).unwrap(), h, min, 0).unwrap()
}

/// A definition of `name`: summer time by the rule `summer`, winter time by the rule `winter`.
fn zone_text(name: &str, offsets: (&str, &str), summer: (&str, &str), winter: (&str, &str)) -> String {
    let (standard, daylight) = offsets;
    format!(
        "BEGIN:VTIMEZONE\r\nTZID:{name}\r\nBEGIN:DAYLIGHT\r\nTZOFFSETFROM:{standard}\r\nTZOFFSETTO:{daylight}\r\nDTSTART:{}\r\nRRULE:{}\r\nEND:DAYLIGHT\r\n\
BEGIN:STANDARD\r\nTZOFFSETFROM:{daylight}\r\nTZOFFSETTO:{standard}\r\nDTSTART:{}\r\nRRULE:{}\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n",
        summer.0, summer.1, winter.0, winter.1
    )
}

/// The days of a year on which `definition` changes the clocks, with an event at noon on each day of
/// it, read where the calendar is shown in `shown`; and what is said about it.
fn read(definition: &str, name: &str, days: &[(u8, u8)], shown: Zone) -> IcsFile {
    let events: String =
        days.iter().map(|(m, d)| format!("BEGIN:VEVENT\r\nDTSTART;TZID={name}:2026{m:02}{d:02}T120000\r\nDURATION:PT1H\r\nEND:VEVENT\r\n")).collect();
    parse(&format!("BEGIN:VCALENDAR\r\n{definition}{events}END:VCALENDAR\r\n"), &|instant| shown.offset_at(instant))
}

fn starts(file: &IcsFile) -> Vec<DateTime> {
    file.events.iter().map(|e| e.start).collect()
}

/// As tzurl.org defines them. In Israel the clocks go forward on the Friday before the last Sunday
/// of March, in Chile on the first Sunday from September 2 and back on the first from April 2.
fn jerusalem(name: &str) -> String {
    zone_text(
        name,
        ("+0200", "+0300"),
        ("20130329T020000", "FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=23,24,25,26,27,28,29;BYDAY=FR"),
        ("20131027T020000", "FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU"),
    )
}

fn santiago(name: &str) -> String {
    zone_text(
        name,
        ("-0400", "-0300"),
        ("20220911T000000", "FREQ=YEARLY;BYMONTH=9;BYMONTHDAY=2,3,4,5,6,7,8;BYDAY=SU"),
        ("20230402T000000", "FREQ=YEARLY;BYMONTH=4;BYMONTHDAY=2,3,4,5,6,7,8;BYDAY=SU"),
    )
}

#[test]
fn a_weekday_in_a_week_of_days_is_when_the_clocks_change() {
    // Under the zone's own name, and under one that nobody knows.
    for (definition, zone) in [(jerusalem as fn(&str) -> String, "Asia/Jerusalem"), (santiago, "America/Santiago")] {
        let there = Zone::named(zone).unwrap();
        let days: Vec<(u8, u8)> = (1..=12).flat_map(|m| (1..=28).map(move |d| (m, d))).collect();
        let noon: Vec<DateTime> = days.iter().map(|(m, d)| at(2026, *m, *d, 12, 0)).collect();
        for name in [zone, "Customized Time Zone"] {
            let file = read(&definition(name), name, &days, there);
            assert_eq!(starts(&file), noon, "{name}");
            assert!(file.notes.is_empty(), "{name}: {:?}", file.notes);
        }
        // Read elsewhere, an event keeps the zone it was made in.
        let file = read(&definition("Customized Time Zone"), "Customized Time Zone", &[(7, 15)], Zone::UTC);
        assert_eq!(starts(&file), [DateTime::from_timestamp(there.instant(at(2026, 7, 15, 12, 0)), 0)]);
        assert_eq!(Zone::named(&file.events[0].start_zone).unwrap().offset_seconds_at(1_800_000_000), there.offset_seconds_at(1_800_000_000));
    }
    // The days in another order, and a week that not every February has whole.
    let shuffled = jerusalem("Customized Time Zone").replace("23,24,25,26,27,28,29", "29,23,28,24,27,25,26");
    assert_eq!(starts(&read(&shuffled, "Customized Time Zone", &[(3, 26), (3, 27)], Zone::UTC)), [at(2026, 3, 26, 10, 0), at(2026, 3, 27, 9, 0)]);
    let february = jerusalem("Customized Time Zone").replace("BYMONTH=3;", "BYMONTH=2;");
    assert_eq!(starts(&read(&february, "Customized Time Zone", &[(2, 26), (2, 27)], Zone::UTC)), [at(2026, 2, 26, 10, 0), at(2026, 2, 27, 9, 0)]);
}

#[test]
fn a_zone_with_a_rule_that_cant_be_read_is_the_one_of_its_name() {
    let jerusalem_time = Zone::named("Asia/Jerusalem").unwrap();
    let days = [(1, 15), (7, 15)];
    for rule in [
        // How tzurl.org has the years up to 2012.
        "FREQ=YEARLY;BYYEARDAY=-275,-276,-277,-278,-279,-280,-281;BYDAY=FR",
        "FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=23,24,25;BYDAY=FR",
        "FREQ=YEARLY;BYMONTH=3;BYDAY=FR",
        "FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=-3",
        "FREQ=YEARLY;BYMONTH=3,4;BYDAY=1FR",
        "FREQ=YEARLY;BYMONTH=3;BYDAY=FR;BYSETPOS=-1",
        "FREQ=MONTHLY;INTERVAL=12;BYDAY=-1FR",
    ] {
        let define = |name: &str| jerusalem(name).replace("FREQ=YEARLY;BYMONTH=3;BYMONTHDAY=23,24,25,26,27,28,29;BYDAY=FR", rule);
        for name in ["Asia/Jerusalem", "Israel Standard Time"] {
            let file = read(&define(name), name, &days, jerusalem_time);
            assert_eq!(starts(&file), [at(2026, 1, 15, 12, 0), at(2026, 7, 15, 12, 0)], "{name} {rule}");
            assert!(file.notes.is_empty(), "{name} {rule}: {:?}", file.notes);
        }
        // The place it says it is will do.
        let placed = define("Customized Time Zone").replacen("\r\nBEGIN", "\r\nX-LIC-LOCATION:Asia/Jerusalem\r\nBEGIN", 1);
        let file = read(&placed, "Customized Time Zone", &days, jerusalem_time);
        assert_eq!((starts(&file), file.notes.len()), (vec![at(2026, 1, 15, 12, 0), at(2026, 7, 15, 12, 0)], 0), "{rule}");
        // Nothing says which zone it is: what can be read of it, and a word about that.
        let file = read(&define("Customized Time Zone"), "Customized Time Zone", &days, jerusalem_time);
        assert_eq!(starts(&file)[0], at(2026, 1, 15, 12, 0), "{rule}");
        assert_eq!(
            file.notes,
            ["The time zone \"Customized Time Zone\" is defined in the file by rules that can't all be read: some of its times may be off."],
            "{rule}"
        );
    }
}

#[test]
fn a_definition_that_isnt_kept_whole_gives_way_to_the_name() {
    let berlin = Zone::named("Europe/Berlin").unwrap();
    let part = |year: i32| {
        format!(
            "BEGIN:DAYLIGHT\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nDTSTART:{year}0401T020000\r\nEND:DAYLIGHT\r\n\
BEGIN:STANDARD\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nDTSTART:{year}1001T030000\r\nEND:STANDARD\r\n"
        )
    };
    let dates = |months: &str| (1950..2030).map(|year| format!("{year}{months}T020000")).collect::<Vec<_>>().join(",");
    for definition in [
        // Year by year, more of them than are kept.
        (1950..2030).map(part).collect::<String>(),
        // The same as dates.
        format!(
            "BEGIN:DAYLIGHT\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nDTSTART:19490401T020000\r\nRDATE:{}\r\nEND:DAYLIGHT\r\n\
BEGIN:STANDARD\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nDTSTART:19491001T030000\r\nRDATE:{}\r\nEND:STANDARD\r\n",
            dates("0401"),
            dates("1001")
        ),
        // A part without its offsets.
        "BEGIN:DAYLIGHT\r\nDTSTART:19700329T020000\r\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\nEND:DAYLIGHT\r\n\
BEGIN:STANDARD\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nDTSTART:19701025T030000\r\nRRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\nEND:STANDARD\r\n"
            .to_string(),
    ] {
        let text = format!("BEGIN:VTIMEZONE\r\nTZID:Europe/Berlin\r\n{definition}END:VTIMEZONE\r\n");
        let file = read(&text, "Europe/Berlin", &[(1, 15), (7, 15)], berlin);
        assert_eq!(starts(&file), [at(2026, 1, 15, 12, 0), at(2026, 7, 15, 12, 0)], "{}", &definition[..60]);
        assert!(file.notes.is_empty(), "{:?}", file.notes);
    }
}
