// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use mailcraft_model::Address;

#[test]
fn quoted_recipient_is_kept_in_the_envelope() {
    let email = r#""first last"@example.org"#;
    let account = Account { email: "sender@example.org".into(), ..Default::default() };
    let message = Message { to: vec![Address::new("Example Person", email)], ..Default::default() };
    assert_eq!(Envelope::of(&account, &message).unwrap().recipients, [email]);
    let written = mailcraft_mime_model::write_to_send(&message, &WriteOptions::default());
    assert!(String::from_utf8(written).unwrap().contains(&format!("To: Example Person <{email}>\r\n")));
}

#[test]
fn internationalized_recipient_is_kept_in_the_envelope() {
    let account = Account { email: "sender@example.org".into(), ..Default::default() };
    for email in ["δοκιμή@example.org", "📮@example.org"] {
        let message = Message { to: vec![Address::new("Example Person", email)], ..Default::default() };
        assert_eq!(Envelope::of(&account, &message).unwrap().recipients, [email]);
        let written = mailcraft_mime_model::write_to_send(&message, &WriteOptions::default());
        assert!(String::from_utf8(written).unwrap().contains(&format!("To: Example Person <{email}>\r\n")));
    }
}

#[test]
fn unusual_valid_mailboxes_are_not_rewritten() {
    let account = Account { email: "sender@example.org".into(), ..Default::default() };
    for email in ["person@[tag:<>,;()\"@]", "user@example\u{a0}", "\"a@b, c\"@[tag:@]"] {
        let message = Message { to: vec![Address::new("Example Person", email)], ..Default::default() };
        assert_eq!(Envelope::of(&account, &message).unwrap().recipients, [email]);
        let written = mailcraft_mime_model::write_to_send(&message, &WriteOptions::default());
        assert!(String::from_utf8(written).unwrap().contains(&format!("To: Example Person <{email}>\r\n")));
    }
}

#[test]
fn malformed_directly_stored_address_is_not_silently_rewritten() {
    let account = Account { email: "sender@example.org".into(), ..Default::default() };
    let message = Message { to: vec![Address::new("", "first..last@example.org")], ..Default::default() };
    assert!(Envelope::of(&account, &message).is_err());
}

#[test]
fn recipients_with_differently_cased_local_parts_are_not_dropped() {
    let account = Account { email: "sender@example.org".into(), ..Default::default() };
    let message = Message {
        to: vec![Address::new("", "bob@example.org"), Address::new("", "Bob@EXAMPLE.ORG"), Address::new("", "bob@EXAMPLE.ORG")],
        ..Default::default()
    };
    assert_eq!(Envelope::of(&account, &message).unwrap().recipients, ["bob@example.org", "Bob@EXAMPLE.ORG"]);
}
