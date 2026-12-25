// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The organisation's address list as recipient suggestions go by it (#3181): who in it a name
//! being typed could be, and whether an address is anybody's there.
//!
//! The window holds the whole list of an Exchange server account in memory (its Offline Address
//! Book, #1393) and hands it to [`super::compose::suggest_beside`] with each question. The session
//! never holds it: nothing of it can reach the mailbox file, a log, or a command's answer. Nothing
//! here asks a server anything; what the window asked one of the addresses its list doesn't have
//! ([`Asked`]) is handed over too.
//!
//! A list may have 200,000 people and a question comes with every key press, so what people are
//! found by is laid out once, as the list comes, and looked up by its start.

use std::collections::HashSet;
use std::sync::Arc;

use mailcraft_model::sync::{DirectoryKind, DirectoryPerson, EwsAddressList};

use super::compose::Typed;

/// A piece of [`Colleagues::text`], and whose it is.
#[derive(Clone, Copy)]
struct Piece {
    from: u32,
    to: u32,
    person: u32,
}

/// An address list, laid out to be asked.
#[derive(Default)]
pub struct Colleagues {
    /// By name, as the list is.
    people: Vec<Arc<DirectoryPerson>>,
    /// What everybody is found by, one after another; the pieces below are parts of it, each
    /// sorted by its text.
    text: String,
    /// The words of each name, folded as words compare: from each word to the end of the name.
    words: Vec<Piece>,
    /// Each name and each main address, whole, in lower case.
    starts: Vec<Piece>,
    /// Every address each entry has, in lower case.
    addresses: Vec<Piece>,
    /// The domains the organisation's own entries (all but the contacts outside it) have addresses at.
    domains: HashSet<String>,
    whole: bool,
}

/// Counts only: who is in the list is the owner's business.
impl std::fmt::Debug for Colleagues {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Colleagues").field("people", &self.people.len()).field("whole", &self.whole).finish_non_exhaustive()
    }
}

impl Colleagues {
    /// `list`, laid out. Its people are taken to be checked ([`DirectoryPerson::checked`]).
    pub fn new(list: &EwsAddressList) -> Colleagues {
        let mut c = Colleagues { whole: !list.more && !list.people.is_empty(), ..Default::default() };
        for p in &list.people {
            if !c.add(p) {
                // More text than can be pointed into: the rest is not in it, and it isn't whole.
                c.whole = false;
                break;
            }
        }
        let text = &c.text;
        for pieces in [&mut c.words, &mut c.starts, &mut c.addresses] {
            pieces.sort_unstable_by(|a, b| said(text, a).cmp(said(text, b)).then(a.person.cmp(&b.person)));
        }
        c
    }

    fn add(&mut self, p: &Arc<DirectoryPerson>) -> bool {
        let Ok(person) = u32::try_from(self.people.len()) else { return false };
        self.people.push(p.clone());
        let name = mailcraft_model::words::words(&p.name).join(" ");
        let Some(folded) = self.push(&name, person) else { return false };
        self.words.push(folded);
        for (at, _) in name.match_indices(' ') {
            let from = folded.from.saturating_add(u32::try_from(at).unwrap_or(u32::MAX)).saturating_add(1);
            self.words.push(Piece { from, ..folded });
        }
        let email = p.email.to_lowercase();
        let (Some(whole), Some(main)) = (self.push(&p.name.to_lowercase(), person), self.push(&email, person)) else { return false };
        self.starts.extend([whole, main]);
        self.addresses.push(main);
        for other in &p.other_addresses {
            let Some(piece) = self.push(&other.to_lowercase(), person) else { return false };
            self.addresses.push(piece);
        }
        if p.kind != DirectoryKind::Contact {
            for address in std::iter::once(&p.email).chain(&p.other_addresses) {
                if let Some(domain) = domain(&address.to_lowercase())
                    && !self.domains.contains(domain)
                {
                    self.domains.insert(domain.to_string());
                }
            }
        }
        true
    }

    fn push(&mut self, text: &str, person: u32) -> Option<Piece> {
        let from = u32::try_from(self.text.len()).ok()?;
        self.text.push_str(text);
        Some(Piece { from, to: u32::try_from(self.text.len()).ok()?, person })
    }

    /// Whether it is the whole list, with somebody in it: only then does somebody missing from it
    /// say anything.
    pub fn is_whole(&self) -> bool {
        self.whole
    }

    pub(crate) fn person(&self, at: u32) -> Option<&DirectoryPerson> {
        self.people.get(usize::try_from(at).ok()?).map(|p| &**p)
    }

    /// Whose address `address` (in lower case) is: the main one, or another of theirs.
    pub(crate) fn whose(&self, address: &str) -> Option<u32> {
        let at = self.addresses.partition_point(|p| said(&self.text, p) < address);
        self.addresses.get(at).filter(|p| said(&self.text, p) == address).map(|p| p.person)
    }

    /// Whether anybody of the organisation in the list has an address at the domain of `address`
    /// (in lower case).
    pub(crate) fn covers(&self, address: &str) -> bool {
        domain(address).is_some_and(|d| self.domains.contains(d))
    }

    /// Everybody `typed` fits ([`Typed::fits`], on the name and the main address), in no order; somebody
    /// may come more than once.
    pub(crate) fn matching(&self, typed: &Typed, mut found: impl FnMut(u32)) {
        for piece in self.beginning(&self.starts, typed.text()) {
            found(piece.person);
        }
        let wanted = typed.words();
        let Some((first, more)) = wanted.split_first() else { return };
        for piece in self.beginning(&self.words, first) {
            if more.is_empty() {
                found(piece.person);
                continue;
            }
            let mut words = said(&self.text, piece).split(' ').skip(1);
            if more.iter().all(|w| words.next().is_some_and(|has| has.starts_with(w.as_str()))) {
                found(piece.person);
            }
        }
    }

    /// The pieces that start with `start`.
    fn beginning<'a>(&'a self, pieces: &'a [Piece], start: &str) -> &'a [Piece] {
        let from = pieces.partition_point(|p| said(&self.text, p) < start);
        let rest = pieces.get(from..).unwrap_or_default();
        rest.get(..rest.partition_point(|p| said(&self.text, p).starts_with(start))).unwrap_or_default()
    }
}

fn said<'a>(text: &'a str, piece: &Piece) -> &'a str {
    text.get(piece.from as usize..piece.to as usize).unwrap_or("")
}

fn domain(address: &str) -> Option<&str> {
    address.rsplit_once('@').map(|(_, domain)| domain)
}

/// An address list the window holds, as it is handed over with a question.
#[derive(Clone, Debug)]
pub struct Held {
    pub list: Arc<Colleagues>,
    /// The server said lately enough that this is its list. One that is older still says who is
    /// there, but no more who isn't: somebody may have joined since.
    pub fresh: bool,
    /// What the server said of the addresses the list doesn't have.
    pub asked: Arc<Asked>,
    /// The server is still to be asked about those `asked` has nothing of. Not when it can't be:
    /// the list alone counts for them then.
    pub asks: bool,
}

/// What a server said of addresses its list doesn't have (a mailbox can be hidden from it): all in
/// lower case.
#[derive(Clone, Default)]
pub struct Asked {
    /// Somebody has them.
    pub exist: HashSet<String>,
    /// It was asked about them, whatever it said.
    pub asked: HashSet<String>,
}

/// Counts only.
impl std::fmt::Debug for Asked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Asked").field("exist", &self.exist.len()).field("asked", &self.asked.len()).finish()
    }
}

impl Held {
    /// Whether `address` (in lower case) not being in it says something: it is whole and fresh,
    /// and covers the address's domain.
    pub(crate) fn speaks_for(&self, address: &str) -> bool {
        self.fresh && self.list.is_whole() && self.list.covers(address)
    }

    /// Whether `address` (in lower case), which the list doesn't have, may still be somebody's: the
    /// server says so, or is yet to be asked.
    pub(crate) fn may_exist(&self, address: &str) -> bool {
        self.asked.exist.contains(address) || (self.asks && !self.asked.asked.contains(address))
    }
}
