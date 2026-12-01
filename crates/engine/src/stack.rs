// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A conversation stacked in the reading pane (`view.conversationSettings`, #1778): which of its
//! messages it lists.
//!
//! The work is bounded, whatever the length of a conversation: the pane lists at most [`LISTED`]
//! messages (the selected one and the newest; it says how many older ones it leaves out) and
//! shows at most [`WHOLE`] of them whole besides the selected one; the others are rows that open
//! their message when clicked. Selecting reads only the selected message, as it does read alone;
//! the others are read as the owner opens them in the column or scrolls them into view.

use mailcraft_model::Id;

/// Most messages of a conversation the pane lists.
pub const LISTED: usize = 200;
/// Most messages the pane shows whole at once besides the selected one.
pub const WHOLE: usize = 48;

/// The messages of `thread` (oldest first) the pane lists: the newest [`LISTED`], or, when the
/// selected one (`focus`) is older than those, it and the newest but one; oldest first.
pub fn listed(thread: &[Id], focus: Id) -> Vec<Id> {
    let newest = |n: usize| thread.get(thread.len().saturating_sub(n)..).unwrap_or(thread);
    if thread.len() <= LISTED || newest(LISTED).contains(&focus) {
        return newest(LISTED).to_vec();
    }
    let mut ids = vec![focus];
    ids.extend_from_slice(newest(LISTED - 1));
    ids
}
