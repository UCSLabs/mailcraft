// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a server says about where public folder requests go is held to what a header field may
//! carry.

use super::*;

#[test]
fn only_an_address_like_word_becomes_a_header_value() {
    assert_eq!(header_value(" pf@example.org ").as_deref(), Some("pf@example.org"));
    for hostile in ["", "no-at-sign", "a@b\r\nX-Evil: 1", "a b@example.org", "a@example.org\0", "ä@example.org"] {
        assert_eq!(header_value(hostile), None, "{hostile:?}");
    }
    assert_eq!(header_value(&format!("{}@example.org", "a".repeat(400))), None);
}

#[test]
fn settings_an_answer_doesnt_give_whole_make_no_route() {
    let answer = |settings: &str| format!("<a><UserSettings>{settings}</UserSettings></a>");
    let one = |name: &str, value: &str| format!("<UserSetting><Name>{name}</Name><Value>{value}</Value></UserSetting>");
    let both = one("PublicFolderInformation", "tree@example.org") + &one("InternalRpcClientServer", "box@example.org");
    assert!(hierarchy_of(answer(&both).as_bytes()).is_some());
    assert_eq!(hierarchy_of(answer(&one("PublicFolderInformation", "tree@example.org")).as_bytes()), None);
    assert_eq!(hierarchy_of(b"not xml <"), None);
}

/// Exchange allows `!` (and the rest of what an SMTP address may hold) in a public folder mailbox
/// alias: such an address is a route the server supplied, not noise to drop (#1270 review).
#[test]
fn an_smtp_alias_with_an_exclamation_still_routes() {
    assert_eq!(header_value("pf!west@example.org").as_deref(), Some("pf!west@example.org"));
    let answer = |settings: &str| format!("<a><UserSettings>{settings}</UserSettings></a>");
    let one = |name: &str, value: &str| format!("<UserSetting><Name>{name}</Name><Value>{value}</Value></UserSetting>");
    let both = one("PublicFolderInformation", "pf!west@example.org") + &one("InternalRpcClientServer", "box!west@example.org");
    assert!(hierarchy_of(answer(&both).as_bytes()).is_some(), "the folder tree keeps the route the server gave");
}
