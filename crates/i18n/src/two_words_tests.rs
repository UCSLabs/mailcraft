// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Words that are one in English and two in other languages: each has a context of its own.

use super::*;

/// "On", under a switch and before a date ("On March 5" in the recurrence dialog, #3798).
#[test]
fn a_switch_is_not_on_as_a_date_is() {
    let date = "before a month and a day";
    for (lang, switch, day) in [
        (Lang::German, "An", "Am"),
        (Lang::French, "Activé", "Le jour"),
        (Lang::Spanish, "Activado", "El día"),
        (Lang::Italian, "Attivato", "Il"),
        (Lang::Dutch, "Aan", "Op"),
        (Lang::Romanian, "Activat", "Pe"),
        (Lang::Japanese, "オン", "日付:"),
    ] {
        assert_eq!((lang.t("On"), lang.tc(date, "On")), (switch, day), "{lang:?}");
    }
    for lang in Lang::ALL.into_iter().filter(|l| !matches!(l, Lang::English | Lang::Pseudo)) {
        assert_ne!(lang.t("On"), lang.tc(date, "On"), "{lang:?}");
    }
}
