// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message the owner sent to themselves is in the mailbox twice: as it was sent, in Sent Items,
//! and as it arrived. A conversation has it once.

use std::collections::{HashMap, HashSet};

use crate::{Id, Message};

/// Of the messages `of` one conversation, those to leave out so that each one the owner sent to
/// themselves is there once. Messages of one account with one Message-ID and one sender are copies
/// of each other when one is in Sent Items and another isn't. `sent` is every Sent Items
/// ([`crate::Mailbox::sent_folders`]).
///
/// A copy that is `kept` always stays. Of the rest, each copy in Sent Items is left out, and each
/// that arrived only where one in Sent Items is kept. (There may be several of either: a message
/// copied to another folder, or one its server was given twice.) Copies that are all in Sent Items,
/// or all outside it, stay as they are.
pub fn second_copies(sent: &HashSet<Id>, of: &[&Message], kept: impl Fn(&Message) -> bool) -> HashSet<Id> {
    let key = |m: &Message| (m.message_id.clone(), m.account, m.from.email.to_ascii_lowercase());
    let mut went: HashMap<_, Vec<&Message>> = HashMap::new();
    for m in of.iter().filter(|m| !m.message_id.is_empty() && !m.draft && sent.contains(&m.folder)) {
        went.entry(key(m)).or_default().push(m);
    }
    let mut out = HashSet::new();
    if went.is_empty() {
        return out;
    }
    for arrived in of.iter().filter(|m| !m.draft && !sent.contains(&m.folder)) {
        for sent_copy in went.get(&key(arrived)).into_iter().flatten() {
            if !kept(sent_copy) {
                out.insert(sent_copy.id);
            } else if !kept(arrived) {
                out.insert(arrived.id);
            }
        }
    }
    out
}
