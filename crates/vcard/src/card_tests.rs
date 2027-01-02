// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A contacts server's resource: one whole card, a group, or nothing that can be believed.

use super::*;

const ADA: &str = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ada Example\r\nUID:a\r\nEND:VCARD\r\n";

#[test]
fn one_whole_card_is_somebody() {
    let ServerCard::Person(c) = read_card(ADA) else { panic!("a person") };
    assert_eq!((c.display_name.as_str(), c.uid.as_str()), ("Ada Example", "a"));
    assert!(matches!(read_card(&format!("\u{feff}{}", ADA.replace("\r\n", "\n"))), ServerCard::Person(_)));
    for line in ["KIND:individual", "NOTE:group", "NICKNAME:group"] {
        let card = ADA.replace("UID:a", line);
        assert!(matches!(read_card(&card), ServerCard::Person(_)), "{line} is no group");
    }
}

#[test]
fn a_group_is_no_person() {
    assert_eq!(read_card("BEGIN:VCARD\nVERSION:4.0\nKIND:group\nFN:Family\nMEMBER:urn:uuid:1\nEND:VCARD\n"), ServerCard::Group);
    assert_eq!(read_card("BEGIN:VCARD\nVERSION:3.0\nFN:Family\nX-ADDRESSBOOKSERVER-KIND:group\nEND:VCARD\n"), ServerCard::Group);
}

/// What comes before the card or after its end is no part of it, nor is what is left then all of it.
#[test]
fn a_part_of_a_card_several_or_none_says_nothing() {
    for (which, text) in [
        ("nothing", ""),
        ("a page", "<html>busy</html>"),
        ("no end", "BEGIN:VCARD\r\nFN:Ada"),
        ("only an end", "END:VCARD"),
        ("two cards", &ADA.repeat(2)),
        ("nothing in it", "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:\r\nEND:VCARD\r\n"),
        ("something before it", &format!("NOTE:x\r\n{ADA}")),
        ("something after it", &format!("{ADA}FN:Trailing\r\n")),
        ("something after it and a second end", &format!("{ADA}FN:Trailing\r\nEND:VCARD\r\n")),
    ] {
        assert_eq!(read_card(text), ServerCard::Unreadable, "{which}");
    }
    assert!(matches!(read_card(&format!("{ADA}\r\n \r\n")), ServerCard::Person(_)), "blank lines are nothing");
}

proptest::proptest! {
    #[test]
    fn any_text_is_read_without_a_panic(text in proptest::prelude::any::<String>()) {
        let _ = read_card(&text);
        let _ = read_card(&format!("BEGIN:VCARD\r\n{text}\r\nEND:VCARD\r\n"));
    }
}
