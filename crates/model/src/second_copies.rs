// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message the owner sent to themselves is in the mailbox twice: as it was sent, in Sent Items,
//! and as it arrived. A conversation has it once.

use std::collections::{HashMap, HashSet};

use crate::{Id, Message};

/// Of the messages `of` one conversation, those to leave out so that each one the owner sent to
/// themselves is there once. Of the two copies the one that is `kept` stays, else the one that
/// arrived; where both are, both do. `sent` is every Sent Items ([`crate::Mailbox::sent_folders`]).
///
/// They are two copies of one message by their Message-ID and who it is from; one in Sent Items and
/// one that isn't: any others that say the same id are as they come. (More than one may be in Sent
/// Items, a message copied there or one its server was given twice: each is a second copy.)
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
        for went in went.get(&key(arrived)).into_iter().flatten() {
            if !kept(went) {
                out.insert(went.id);
            } else if !kept(arrived) {
                out.insert(arrived.id);
            }
        }
    }
    out
}
