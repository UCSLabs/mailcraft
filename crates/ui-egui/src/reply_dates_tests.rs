// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which date an automatic reply names last.

use mailcraft_time::Date;
use proptest::prelude::*;

use crate::reply_dates::{Written, last_date};

const GERMAN: [&str; 3] = ["Januar", "Februar", "M\u{e4}rz"];

fn read(text: &str, day_first: bool) -> Option<String> {
    let month = |word: &str| GERMAN.iter().position(|m| *m == word).and_then(|m| u8::try_from(m + 1).ok());
    last_date(text, Date::new(2027, 1, 10).unwrap(), &Written { day_first, month: &month }).map(|d| d.iso())
}

#[test]
fn the_last_date_named_is_read() {
    for (text, date) in [
        ("I am back on 5 January.", "2027-01-05"),
        ("Back on the 5th of January 2026", "2026-01-05"),
        ("Away from 20 December until 4 January", "2027-01-04"),
        ("Away 28th Dec - 12th Jan, then back", "2027-01-12"),
        ("I return on January 5th, 2027.", "2027-01-05"),
        ("Away January 5-12, 2027", "2027-01-12"),
        ("Away January 5 to 8", "2027-01-08"),
        ("Away January 5, 8 people can help", "2027-01-05"),
        ("Zur\u{fc}ck am 5. Januar 2027", "2027-01-05"),
        ("Zur\u{fc}ck am 3. M\u{e4}rz", "2027-03-03"),
        ("Back 05/01/2027", "2027-01-05"),
        ("Back 05/01", "2027-01-05"),
        ("Back 5.1.27, in the morning", "2027-01-05"),
        ("Back 2027-01-05.", "2027-01-05"),
        ("Back 12/25/2026", "2026-12-25"),
        ("Back on 5 May", "2027-05-05"),
        ("Back in September, 3 Sept", "2026-09-03"),
    ] {
        assert_eq!(read(text, true).as_deref(), Some(date), "{text}");
    }
    assert_eq!(read("Back 02/01/2027", false).as_deref(), Some("2027-02-01"));
}

#[test]
fn what_names_no_day_is_no_date() {
    for text in [
        "",
        "I am away until next Monday.",
        "Our desk is open 24/7, for 1/2 the price",
        "Call 01.02.03.04.05 or 555-1234",
        "Version 1.2.3.4",
        "You may 2 days later ask again",
        "I am away in January",
        "Ask for 31 February 2027",
        "Between 10.30 and 11.45, room 12-14",
    ] {
        assert_eq!(read(text, true), None, "{text}");
    }
}

proptest! {
    #[test]
    fn any_text_is_read_without_a_fault(text in "[0-9a-zA-Z/. ,\\-\u{2013}\u{e9}\u{5d0}]{0,60}", any in ".{0,80}") {
        let _ = (read(&text, true), read(&text, false), read(&any, true));
    }
}
