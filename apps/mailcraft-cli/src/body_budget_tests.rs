// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Every command, also one that opens no mailbox by itself, has the budget of a program whose
//! searches read the bodies (#3599 review): `file.open` in it opens with that one.

#[test]
fn every_command_keeps_the_bodies_its_searches_read() {
    let _ = crate::run(&["info".to_string()]);
    assert_eq!(mailcraft_engine::store::engine_body_budget(), mailcraft_engine::store::content_ceiling());
}
