// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Arabic reply and forward prefixes (#1563).
use super::normalize_subject;

#[test]
fn arabic_reply_and_forward_prefixes_are_stripped() {
    assert_eq!(normalize_subject("رد: إعادة توجيه: الغداء"), "الغداء");
    // Without the hamza, and with a right-to-left mark before the colon.
    assert_eq!(normalize_subject("اعادة توجيه: الغداء"), "الغداء");
    assert_eq!(normalize_subject("رد\u{200f}: الغداء"), "الغداء");
    // A word that only begins like a prefix stays.
    assert_eq!(normalize_subject("ردود: الغداء"), "ردود: الغداء");
}
