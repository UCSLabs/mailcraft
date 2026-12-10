// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use crate::*;

#[test]
fn folded_display_names_are_unfolded_without_accepting_header_injection() {
    for (input, name) in [
        ("Ada\r\n Lovelace <ada@example.org>", "Ada Lovelace"),
        ("Ada\r\n\tLovelace <ada@example.org>", "Ada Lovelace"),
        ("\"Ada\r\n Lovelace\" <ada@example.org>", "Ada Lovelace"),
    ] {
        assert_eq!(Address::parse(input), Some(Address::new(name, "ada@example.org")), "{input:?}");
    }
    for input in ["Ada\nLovelace <ada@example.org>", "Ada\rLovelace <ada@example.org>", "Ada\r\nBcc: victim@example.org <ada@example.org>"] {
        assert!(!Address::parse(input).unwrap().is_valid(), "{input:?}");
    }
}

#[test]
fn unusual_domain_literals_and_unicode_are_preserved() {
    let email = "person@[tag:<>,;()\"@]";
    let list = Address::parse_list(&format!("Example <{email}>, user@example\u{a0}"));
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].email, email);
    assert_eq!(list[1].email, "user@example\u{a0}");
    assert!(list.iter().all(Address::is_valid));
    assert_eq!(canonical_email("person@[tag: a\r\n b ]"), Some("person@[tag:ab]".to_string()));
    assert_eq!(split_email("\"a@b\"@[tag:@]"), Some(("\"a@b\"", "[tag:@]")));
    assert_eq!(canonical_email("user(\u{85})@example.org"), Some("user@example.org".to_string()));
    assert_eq!(Address::parse("Name\u{85}Suffix <user@example.org>").unwrap().name, "Name\u{85}Suffix");
}

#[test]
fn a_name_ending_in_a_quote_survives_the_round_trip() {
    for name in ["Ada \"Countess\"", "Bob \"Bobby\"", "A\\B, C"] {
        let list = vec![Address::new(name, "ada@example.org")];
        assert_eq!(Address::parse_list(&format_list(&list)), list, "{name}");
    }
}

/// A name written back quoted, with a quote, a backslash, a comma or a semicolon in it, reads back
/// as the same one name (#1262).
#[test]
fn a_name_written_back_quoted_reads_back_the_same() {
    for typed in ["O\"Brien, Pat", "Smith, John", "Doe; Jane", "back\\slash, too", "\"", "plain"] {
        let line = Address::new("", typed).quoted();
        assert_eq!(Address::parse_list(&line), [Address::new("", typed)], "{line}");
        let twice = format!("{line}; {}", Address::new("", typed).quoted());
        assert_eq!(Address::parse_list(&twice).len(), 2, "{twice}");
    }

    assert_eq!(Address::parse("\"O\\\"Brien, Pat\""), Some(Address::new("", "O\"Brien, Pat")));
    assert_eq!(Address::parse("\"a@example.org\""), Some(Address::new("", "a@example.org")));
}

#[test]
fn quoted_local_parts_keep_spaces_and_delimiters() {
    for email in [
        r#""first last"@example.org"#,
        r#""a,b;@c"@example.org"#,
        r#""a\\b"@example.org"#,
        r#""a\"b"@example.org"#,
        "δοκιμή@example.org",
        "ada@localhost",
        "ada@[IPv6:2001:db8::1]",
    ] {
        let line = format!("Example Person <{email}>; other@example.org");
        let parsed = Address::parse_list(&line);
        assert_eq!(parsed, [Address::new("Example Person", email), Address::new("", "other@example.org")]);
        assert!(parsed[0].is_valid(), "{email}");
        assert!(Address::parse(email).unwrap().is_valid(), "{email}");
    }

    for bad in [r#"first last@example.org"#, "\"a\r\nb\"@example.org", r#""a"b"@example.org"#] {
        assert!(!Address::new("", bad).is_valid(), "{bad:?}");
    }
    assert!(!Address::parse("'test 3'@example.org").unwrap().is_valid());
    assert!(Address::parse("o'brien@example.org").unwrap().is_valid());
}

#[test]
fn address_lists_accept_groups_comments_and_obsolete_mailboxes() {
    let line = r#"Friends: ada(comment)@example.org, "Bob, B" <@relay.example.org:"first last".team@example.org>; carol@[IPv6:2001:db8::1]"#;
    assert_eq!(
        Address::parse_list(line),
        [
            Address::new("", "ada@example.org"),
            Address::new("Bob, B", r#""first last.team"@example.org"#),
            Address::new("", "carol@[IPv6:2001:db8::1]"),
        ]
    );
    assert_eq!(Address::parse_list("alice@example.org (Alice)"), [Address::new("Alice", "alice@example.org")]);
    assert_eq!(Address::parse_list(r#""Team@work": ada@example.org, bob@example.org;"#).len(), 2);
}

#[test]
fn malformed_lists_never_discard_a_recipient() {
    for line in [
        "Friends: ada@example.org",
        "ada@example.org (unfinished",
        "Ada <ada@example.org> bob@example.org",
        "alice bob@example.org",
        "a..b@example.org",
        "<alice@example.org><bob@example.org>",
    ] {
        let addresses = Address::parse_list(line);
        assert!(addresses.iter().any(|a| !a.is_valid()), "{line}: {addresses:?}");
    }
}

proptest::proptest! {
    #[test]
    fn arbitrary_recipient_text_never_panics(text in proptest::prelude::any::<String>()) {
        let _ = Address::parse_list(&text);
        let _ = canonical_email(&text);
    }
}
