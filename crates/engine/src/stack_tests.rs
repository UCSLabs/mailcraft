// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What a stacked conversation lists (#1778).

use mailcraft_model::Id;

use crate::stack::{LISTED, listed};

#[test]
fn the_selected_message_is_listed_however_long_its_conversation() {
    let thread: Vec<Id> = (1..=250).collect();
    let newest = listed(&thread, 240);
    assert_eq!((newest.len(), newest.first(), newest.last()), (LISTED, Some(&51), Some(&250)));
    let oldest = listed(&thread, 1);
    assert_eq!((oldest.len(), oldest.first(), oldest.get(1), oldest.last()), (LISTED, Some(&1), Some(&52), Some(&250)));
    assert_eq!(listed(&thread[..5], 3), thread[..5].to_vec());
}
