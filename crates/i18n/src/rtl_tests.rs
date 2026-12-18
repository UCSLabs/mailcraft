// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which languages are written from right to left (#1683).
use crate::Lang;

#[test]
fn only_hebrew_and_arabic_are_right_to_left() {
    for lang in Lang::ALL {
        assert_eq!(lang.is_rtl(), matches!(lang, Lang::Hebrew | Lang::Arabic), "{}", lang.code());
    }
}
