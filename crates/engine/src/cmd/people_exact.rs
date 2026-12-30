// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! People › Merge Duplicates › Merge All Exact Copies: every contact that is there more than once,
//! the same to the letter, is left there once.
//!
//! **What an exact copy is.** Two contacts of one contacts folder that say the same in everything
//! the owner can see of them, and in everything kept that isn't shown: their keys and certificates,
//! whether the owner has confirmed what an agent wrote, the imported file they came from, and, on a
//! contacts server (CardDAV), what the server's own card says that MailCraft doesn't show (a photo,
//! which number is the preferred one). A copy whose card can't be looked at is not taken for one:
//! it is not here, or the contact is still being sent; nor is a contact of a Microsoft, Exchange or
//! JMAP account, whose server may have more of it (a photo) than is fetched. What is each contact's own by its nature
//! doesn't count: which contact of its server it is, its vCard UID, where in an imported file it
//! was, and whether it is a favourite.
//!
//! **Which one stays.** A favourite before one that isn't, then the oldest. (Mail knows people by
//! address, not by contact, and exact copies have the same addresses: it was as much with one as
//! with another.) It becomes a favourite when any copy is one, and remembers where in imported files
//! all of them were. Nothing of it changes that a server keeps, so the copies' deletions wait for
//! nothing ([`super::contacts_merge`]), unless something else of it waits already.

use std::collections::HashMap;

use mailcraft_model::{Contact, Id, Origin};
use serde_json::{Value, json};

use super::dav_contacts_up::{KeptCard, card_kept};
use super::people_merge::{import_places, locked};
use super::{contacts_merge, fail, people};
use crate::{CmdError, CmdResult, CommandSpec, Session};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("people.exactDuplicates", "Count Exact Copies of Contacts", "People", count).pure().params(COUNT),
        CommandSpec::new("people.mergeExact", "Merge All Exact Copies", "People", merge).params(MERGE),
    ]
}

const COUNT: &str = r#"{} → {"people": number (contacts that have exact copies), "copies": number (what people.mergeExact would delete)}: contacts of one contacts folder that are the same in everything, shown or not; none of a Microsoft, Exchange or JMAP account, whose server may have more of a contact than MailCraft fetches"#;
const MERGE: &str = r#"{} — of every contact that has exact copies in its contacts folder (people.exactDuplicates counts them) one is kept, a favourite if any was, and the copies are deleted, on their server too: {"people", "copies"}. One undo step"#;

/// A contact and the exact copies of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Copies {
    pub keep: Id,
    /// By id.
    pub copies: Vec<Id>,
}

/// What `c` says, but for what is each contact's own: the same text for exact copies.
fn content(c: &Contact) -> Option<String> {
    let c = Contact {
        id: 0,
        favorite: false,
        uid: String::new(),
        imported: String::new(),
        origin: Origin::default(),
        folder: 0,
        moved_from: 0,
        waiting: Default::default(),
        unlisted: 0,
        merge_hold: None,
        addresses: c.addresses.iter().map(|a| a.text()).collect(),
        ..c.clone()
    };
    serde_json::to_string(&c).ok()
}

/// The search for exact copies: one pass over the contacts, then the servers' cards of those that
/// are alike in what is shown. Those are files, so a window goes through them a few at a time.
#[derive(Default)]
pub struct Search {
    /// Contacts alike in all but their cards, still to be looked at; the last one is next.
    groups: Vec<Vec<Id>>,
    /// How many of the next group's cards are known.
    known: usize,
    /// What was read: a card under the same address and ETag isn't read twice.
    cards: HashMap<Id, (KeptCard, Option<String>)>,
    found: Vec<Copies>,
}

impl Search {
    /// Starts again, for the contacts as they are now.
    pub fn start(&mut self, s: &Session) {
        let mut alike: HashMap<(Id, Id, String), Vec<Id>> = HashMap::new();
        for c in s.mailbox.contacts.values().filter(|c| locked(&s.mailbox, c).is_none()) {
            if let Some(content) = content(c) {
                alike.entry((c.folder, c.origin.account, content)).or_default().push(c.id);
            }
        }
        self.groups = alike.into_values().filter(|g| g.len() >= 2).collect();
        self.cards.retain(|id, _| s.mailbox.contact(*id).is_some());
        (self.known, self.found) = (0, Vec::new());
    }

    /// Goes on with the same contacts while `more` says so (asked before each file is read).
    /// Whether it is through: [`Search::found`] is the answer then.
    pub fn go_on(&mut self, s: &Session, mut more: impl FnMut() -> bool) -> bool {
        while let Some(group) = self.groups.last() {
            for id in group.iter().skip(self.known) {
                if let Some(Some(card)) = s.mailbox.contact(*id).and_then(|c| card_kept(s, c))
                    && self.cards.get(id).is_none_or(|(known, _)| *known != card)
                {
                    if !more() {
                        return false;
                    }
                    let rest = card.rest(s);
                    self.cards.insert(*id, (card, rest));
                }
                self.known = self.known.saturating_add(1);
            }
            let mut same: HashMap<&str, Vec<&Contact>> = HashMap::new();
            for c in group.iter().filter_map(|id| s.mailbox.contact(*id)) {
                let rest = match card_kept(s, c) {
                    Some(None) => Some(""),
                    Some(Some(_)) => self.cards.get(&c.id).and_then(|(_, rest)| rest.as_deref()),
                    None => None,
                };
                if let Some(rest) = rest {
                    same.entry(rest).or_default().push(c);
                }
            }
            for group in same.into_values().filter(|g| g.len() >= 2) {
                let Some(keep) = group.iter().min_by_key(|c| (!c.favorite, c.id)).map(|c| c.id) else { continue };
                self.found.push(Copies { keep, copies: group.iter().map(|c| c.id).filter(|id| *id != keep).collect() });
            }
            self.known = 0;
            self.groups.pop();
        }
        self.found.sort_by_key(|g| g.keep);
        true
    }

    /// Every contact found that has exact copies, by its id.
    pub fn found(&self) -> &[Copies] {
        &self.found
    }
}

/// Every contact that has exact copies, by its id.
pub fn find(s: &Session) -> Vec<Copies> {
    let mut search = Search::default();
    search.start(s);
    search.go_on(s, || true);
    search.found
}

/// How many contacts have exact copies, and how many copies that is.
pub fn counts(found: &[Copies]) -> (usize, usize) {
    (found.len(), found.iter().map(|g| g.copies.len()).sum())
}

fn count(s: &mut Session, _: &Value) -> CmdResult {
    let (people, copies) = counts(&find(s));
    Ok(json!({"people": people, "copies": copies}))
}

fn merge(s: &mut Session, _: &Value) -> CmdResult {
    let found = find(s);
    if found.is_empty() {
        return Err(fail("no contact has an exact copy"));
    }
    for group in &found {
        merge_one(s, group)?;
    }
    if let Some(group) = s.sel.contact.and_then(|id| found.iter().find(|g| g.copies.contains(&id))) {
        s.sel.contact = Some(group.keep);
        people::reveal(s, group.keep);
    }
    let (people, copies) = counts(&found);
    Ok(json!({"people": people, "copies": copies}))
}

fn merge_one(s: &mut Session, group: &Copies) -> Result<(), CmdError> {
    let all: Vec<&Contact> = std::iter::once(&group.keep).chain(&group.copies).filter_map(|id| s.mailbox.contact(*id)).collect();
    let mut kept = all.first().map(|c| (*c).clone()).ok_or_else(|| fail("the contact is gone"))?;
    kept.favorite = all.iter().any(|c| c.favorite);
    kept.imported = import_places(&all);
    if kept.uid.trim().is_empty() {
        kept.uid = all.iter().map(|c| c.uid.trim()).find(|u| !u.is_empty()).unwrap_or_default().to_string();
    }
    contacts_merge::join(&mut s.mailbox, kept, &group.copies)
}
