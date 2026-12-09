// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use mailcraft_model::Address;

#[test]
fn graph_mime_keeps_quoted_and_internationalized_recipients() {
    for email in ["\"first last\"@example.org", "δοκιμή@example.org", "\"a@b\"@[tag:@]"] {
        let message = Message { to: vec![Address::new("Example", email)], ..Default::default() };
        let mime = STANDARD.decode(mime_body(&message).unwrap()).unwrap();
        assert!(String::from_utf8(mime).unwrap().contains(&format!("To: Example <{email}>\r\n")));
    }
}

#[test]
fn graph_holds_invalid_recipient_instead_of_rewriting_it() {
    let message = Message { to: vec![Address::new("", "first..last@example.org")], ..Default::default() };
    assert!(mime_body(&message).is_err());
}
