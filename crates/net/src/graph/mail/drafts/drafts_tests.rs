// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

#[test]
fn draft_recipient_addresses_are_preserved_or_refused() {
    let email = "user@exam\u{85}ple\u{a0}";
    let address = Address::new("Example", email);
    let draft = DraftUp { to: Some(vec![address.clone()]), ..Default::default() };
    assert!(recipients_safe(&draft));
    assert_eq!(recipients(&[address])[0]["emailAddress"]["address"], email);

    for bad in ["user@example.org\r\nBcc: other@example.org".to_string(), "a".repeat(321)] {
        let draft = DraftUp { to: Some(vec![Address::new("", bad)]), ..Default::default() };
        assert!(!recipients_safe(&draft));
    }
}
