// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The date fields of the forms follow the window's numeric date (#2517): the order learnt from
//! how the window writes one, `YYYY-MM-DD` understood in every order, and what is neither refused.

use egui_kittest::kittest::Queryable as _;
use mailcraft_time::Date;
use serde_json::json;

use crate::dates::{numeric_hint_of, parse_numeric_with};
use crate::people_view::testing::{self, Window};

const US: &str = "11/23/2027";
const DAY_FIRST: &str = "23.11.2027";
const YEAR_FIRST: &str = "2027/11/23";

fn day(y: i32, m: u8, d: u8) -> Option<Date> {
    Date::new(y, m, d)
}

#[test]
fn the_hint_names_the_numbers_in_the_order_they_are_written() {
    assert_eq!(numeric_hint_of(US), "MM/DD/YYYY");
    assert_eq!(numeric_hint_of(DAY_FIRST), "DD.MM.YYYY");
    assert_eq!(numeric_hint_of(YEAR_FIRST), "YYYY/MM/DD");
    assert_eq!(numeric_hint_of("2027. 11. 23."), "YYYY. MM. DD.");
}

#[test]
fn a_day_is_read_in_the_order_the_window_writes_it() {
    assert_eq!(parse_numeric_with(US, "3/4/2027"), day(2027, 3, 4));
    assert_eq!(parse_numeric_with(DAY_FIRST, "3.4.2027"), day(2027, 4, 3));
    assert_eq!(parse_numeric_with(DAY_FIRST, "30.12.2026"), day(2026, 12, 30));
    assert_eq!(parse_numeric_with(YEAR_FIRST, "2026/12/30"), day(2026, 12, 30));
    // Any separator between the numbers.
    assert_eq!(parse_numeric_with(DAY_FIRST, "30/12/2026"), day(2026, 12, 30));
}

#[test]
fn yyyy_mm_dd_is_read_in_every_order() {
    for probe in [US, DAY_FIRST, YEAR_FIRST] {
        assert_eq!(parse_numeric_with(probe, "2026-12-30"), day(2026, 12, 30), "{probe}");
    }
}

#[test]
fn what_is_not_a_day_is_refused() {
    for text in
        ["", " ", "x", "30.12", "30.12.26", "31.02.2026", "32.01.2026", "30.13.2026", "1.2.3.2026", "30.12.2026.5", "2026-13-01", &"1".repeat(40)]
    {
        assert_eq!(parse_numeric_with(DAY_FIRST, text), None, "{text:?}");
    }
    // A probe that isn't a numeric date reads nothing, never panics.
    assert_eq!(parse_numeric_with("", "30.12.2026"), None);
    assert_eq!(parse_numeric_with("23", "30.12.2026"), None);
}

fn birthday_window() -> Window {
    let mut h = testing::window("view.people");
    let _ = h.state_mut().execute("ui.dismissReminder", json!({"all": true}));
    h.state_mut().execute("ui.dialog", json!({"name": "contact"})).unwrap();
    h.run_steps(3);
    h
}

fn birthday(h: &Window) -> String {
    match &h.state().dialog {
        Some(crate::dialogs::Dialog::Form(crate::forms::Form::Contact(f))) => f.command().1["birthday"].as_str().unwrap_or_default().to_string(),
        other => panic!("no contact form: {:?}", other.as_ref().map(crate::dialogs::Dialog::name)),
    }
}

/// Types `text` into the form's birthday field, which has the keyboard once clicked.
fn type_birthday(h: &mut Window, text: &str) {
    // The first text field of the form with nothing in it: the birthday's.
    let fields: Vec<_> = h.get_all_by_role(egui::accesskit::Role::TextInput).collect();
    let field = fields.iter().rev().find(|f| f.value().is_none_or(|v| v.is_empty())).unwrap();
    field.click();
    h.run_steps(2);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(3);
}

#[test]
fn a_birthday_typed_in_the_windows_order_is_kept_as_a_day() {
    let mut h = birthday_window();
    let shown = crate::dates::numeric(Date::new(2026, 12, 30).unwrap());
    type_birthday(&mut h, &shown);
    assert_eq!(birthday(&h), "2026-12-30", "typed as {shown}");
}

#[test]
fn a_birthday_typed_as_iso_is_still_a_day() {
    let mut h = birthday_window();
    type_birthday(&mut h, "2026-12-30");
    assert_eq!(birthday(&h), "2026-12-30");
}

#[test]
fn a_birthday_that_is_no_day_is_not_kept_as_one() {
    let mut h = birthday_window();
    type_birthday(&mut h, "31.31.2026");
    assert_ne!(birthday(&h), "2026-12-31");
    assert!(Date::parse_iso(&birthday(&h)).is_none(), "{}", birthday(&h));
}
