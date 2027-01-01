// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Of writing mail.

use std::collections::{HashMap, HashSet};

use mailcraft_model::digital_signature::SignatureFormat;

/// What a message being written asks for ([`crate::Compose::follow_up`]): to be reminded if nobody replies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FollowUpPlan {
    /// After so many days from sending.
    Days(u16),
    /// At a time.
    At(i64),
}

/// What the host does so that a draft that is to be Encrypted is kept Encrypted (#30 part 7): a
/// draft is Encrypted to the owner's own key alone, so that nothing in the mailbox file, and
/// nothing any server is given, holds what the owner wrote in the clear. The host has the owner's
/// key and the random numbers; the engine has neither.
pub trait Sealer: Send + Sync {
    /// The body of an Encrypted message (content fields and body, as a message is kept) of the MIME
    /// entity `entity`, in `format`, to the owner's own key for `address`; why not, in words.
    fn seal(&self, format: SignatureFormat, address: &str, entity: &[u8], now: i64) -> Result<Vec<u8>, String>;
}

/// What the owner's mail to each address counts for: the sum of `send_weight` and the latest
/// send (as its date, before it is held to now), by lower-cased address. Kept per mailbox revision
/// (`send_counts`).
#[derive(Default)]
pub(crate) struct SendCounts {
    pub(crate) by_address: HashMap<String, (u128, i64)>,
    /// When they were counted: the moment the sends are seen from.
    pub(crate) at: i64,
    /// A message sent, or a delivery report left out for it, is dated ahead of `at`: they are
    /// counted again after `RECOUNT_AHEAD`.
    pub(crate) ahead: bool,
    /// The addresses a delivery report says don't exist, by lower-cased address
    /// ([`crate::cmd::undeliverable`]).
    pub(crate) unknown: HashSet<String>,
    /// The one name each address that may be suggested is shown with, by lower-cased address.
    pub(crate) seen: HashMap<String, Seen>,
    /// `seen` stopped taking new addresses at `MAX_SUGGEST_TRACKED`.
    pub(crate) seen_full: bool,
}

/// An address as mail names it: its first spelling, the name used with it most often (ties: the
/// latest use), and the latest message it is on.
pub(crate) struct Seen {
    pub(crate) email: String,
    pub(crate) name: String,
    pub(crate) last: i64,
}
