// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

#[test]
fn a_title_is_cleaned_and_bounded() {
    assert_eq!(clean("Quarterly\nfigures\u{202e}"), "Quarterlyfigures");
    assert_eq!(clean(&"é".repeat(200)).len(), 254);
}
