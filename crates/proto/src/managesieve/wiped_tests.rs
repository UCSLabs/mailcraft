// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The copies of a password or token a sign-in makes are overwritten when they are let go of.
//! Freed memory can't be read back without `unsafe`, so these hold to what makes it so: each copy
//! is a `Zeroizing`, and none ever outgrew its room, which would have left a piece behind.

use zeroize::Zeroizing;

use super::{MAX_QUOTED, oauthbearer, sign_in_line};
use crate::{encoded, joined, xoauth2};

/// A text that is overwritten when let go of, with exactly the room it was first given.
fn wiped_in_one_piece(text: &Zeroizing<String>) {
    assert_eq!(text.capacity(), text.len());
}

#[test]
fn what_a_sign_in_encodes_is_wiped_and_never_moved() {
    let secret = "s3cret-é".repeat(700);
    for secret in ["x", "hunter2", secret.as_str()] {
        let plain = joined(&["\0", "ada", "\0", secret]);
        assert_eq!(plain.as_str(), format!("\0ada\0{secret}"));
        wiped_in_one_piece(&plain);
        let sent = encoded(&["\0", "ada", "\0", secret]);
        assert_eq!(mailcraft_charset::base64::STANDARD.decode(sent.as_str()).unwrap(), plain.as_bytes());
        wiped_in_one_piece(&sent);
        wiped_in_one_piece(&xoauth2("ada@example.org", secret).unwrap());
        wiped_in_one_piece(&oauthbearer("ada@example.org", secret).unwrap());
    }
}

#[test]
fn the_line_that_carries_the_secret_is_wiped_and_never_moved() {
    // In quotes, with characters to escape, and as a literal.
    for (response, expected) in [
        ("AGFkYQB4".to_string(), "AUTHENTICATE \"PLAIN\" \"AGFkYQB4\"\r\n".to_string()),
        ("\"\\".repeat(40), format!("AUTHENTICATE \"PLAIN\" \"{}\"\r\n", "\\\"\\\\".repeat(40))),
        ("A".repeat(MAX_QUOTED + 1), format!("AUTHENTICATE \"PLAIN\" {{{}+}}\r\n{}\r\n", MAX_QUOTED + 1, "A".repeat(MAX_QUOTED + 1))),
    ] {
        let line: Zeroizing<Vec<u8>> = sign_in_line("PLAIN", &response);
        assert_eq!(String::from_utf8_lossy(&line), expected);
        assert_eq!(line.capacity(), line.len());
    }
}
