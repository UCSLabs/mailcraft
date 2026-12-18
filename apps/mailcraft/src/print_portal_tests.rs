// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;

#[test]
fn the_title_is_one_clean_line_of_bounded_length() {
    assert_eq!(title("Your October invoice is ready"), "Your October invoice is ready");
    assert_eq!(title("Quarterly\nfigures\t2026"), "Quarterly figures 2026");
    assert_eq!(title("Pay\u{202e}fdp.exe\u{0007}"), "Payfdp.exe", "no direction overrides or control characters");
    assert_eq!(title("  \u{200b} "), "MailCraft", "nothing left: MailCraft's name");
    assert_eq!(title(""), "MailCraft");
    let long = title(&"word ".repeat(500));
    assert_eq!(long.chars().count(), MAX_TITLE);
    assert!(long.ends_with('…'));
    let wide = title(&"語".repeat(300));
    assert_eq!(wide.chars().count(), MAX_TITLE);
}

#[test]
fn the_request_path_is_made_from_the_connection_and_the_token() {
    let t = token(3);
    assert!(t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'), "{t}");
    assert_ne!(token(3), token(4));
    assert_eq!(request_path(":1.42", "mailcraft_print_7_0").as_deref(), Some("/org/freedesktop/portal/desktop/request/1_42/mailcraft_print_7_0"));
    assert_eq!(request_path(":1.42", "bad/token"), None);
    assert_eq!(request_path("", "t"), None);
    assert_eq!(request_path(":1.42", ""), None);
}

#[test]
fn the_portal_s_answer_says_whether_it_printed() {
    assert_eq!(outcome(0), Ok(()));
    assert_eq!(outcome(1), Err(PrintError::Cancelled));
    assert_eq!(outcome(2), Err(PrintError::SystemDialog));
    assert_eq!(outcome(u32::MAX), Err(PrintError::SystemDialog));
}
