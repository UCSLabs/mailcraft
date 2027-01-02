// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The buttons of an agent's question.

use crate::agent_gate::answers;

/// The question says "Say yes only if...": the buttons are the answers to it.
#[test]
fn a_question_is_answered_with_yes_or_no() {
    assert_eq!(answers(false), (tl!("Yes"), tl!("No")));
    assert_eq!(answers(true), (tl!("Send Anyway"), tl!("Don't Send")));
}
