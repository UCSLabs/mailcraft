// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Looking up the people of the owner's organisation a name being typed could be (#2886), on a
//! thread of the host's: a token with `People.Read` (the one held, or one had from the account's
//! refresh token for that alone), then Microsoft Graph's People API once.
//!
//! What is typed and who comes back are never in a log line, nor in this module's `Debug` output.
//! Why a lookup came to nothing is said as a kind of failure ([`Why`]), in words of this module's
//! own: never the text of an error, which a server or the system wrote. The refresh token a renewal brings back
//! is not handed on: the account's own stays the one the other jobs keep, and nothing here races
//! them for it.

use mailcraft_model::Address;

use crate::fetch::{Access, Renewal};

/// What a token is had for here, as a failure to have one says it ([`crate::fetch::token_of`]).
#[cfg(not(target_arch = "wasm32"))]
const FOR_PEOPLE: crate::fetch::TokenFor = crate::fetch::TokenFor {
    what: "looking people up",
    not_covered: "sign-in: it doesn't cover looking people up; the owner's permission is needed",
};

/// What of `typed` a lookup sends (`mailcraft_net::graph::search_text`): one line, without
/// quotation marks or backslashes, trimmed, 64 characters at most. The window counts the fewest
/// characters it asks for on this, and keeps its answers by it, so that neither goes by anything
/// that is never sent. `None` when nothing is left, and in a browser, where nothing is looked up.
pub fn sent(typed: &str) -> Option<String> {
    #[cfg(not(target_arch = "wasm32"))]
    return mailcraft_net::graph::search_text(typed);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = typed;
        None
    }
}

/// A lookup to do.
pub struct PeopleLookup {
    /// The account whose organisation is asked (a work or school Microsoft account).
    pub account: u64,
    /// The start of the name, as typed (what of it is sent is `mailcraft_net::graph::search_text`).
    pub typed: String,
    /// The token for it.
    pub access: Access,
    /// The most people to bring back.
    pub most: usize,
}

impl std::fmt::Debug for PeopleLookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PeopleLookup").field("account", &self.account).field("access", &self.access).finish_non_exhaustive()
    }
}

/// Why a lookup brought nobody: the kind of failure, and nothing of an error's text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    /// No token could be had for it (the [`Renewal`] says why).
    NoToken,
    /// Graph didn't take the token: one held for the session is of no use any more.
    TokenRefused,
    /// The account may not look people up (the token doesn't cover it, or its organisation
    /// doesn't let it).
    Forbidden,
    /// "Not now, later": Graph is busy, and for how many seconds it asked to be left alone, when
    /// it said. The token is as good as it was.
    Busy(Option<u32>),
    /// Graph couldn't be reached, or stopped answering.
    Unreachable,
    /// Graph answered something that isn't a list of people.
    Unreadable,
}

impl Why {
    /// The kind of failure `e` is.
    #[cfg(not(target_arch = "wasm32"))]
    fn of(e: &mailcraft_net::NetError) -> Why {
        use mailcraft_net::NetError;
        match e {
            NetError::Busy { retry_after, .. } => Why::Busy(*retry_after),
            NetError::Forbidden(_) => Why::Forbidden,
            e if e.is_refused_sign_in() => Why::TokenRefused,
            e if e.is_unreachable() => Why::Unreachable,
            _ => Why::Unreadable,
        }
    }

    /// The kind, as a log line says it: words of our own, whatever the error said.
    pub fn word(self) -> &'static str {
        match self {
            Why::NoToken => "no token could be had for it",
            Why::TokenRefused => "it didn't take the sign-in",
            Why::Forbidden => "the account may not look people up",
            Why::Busy(_) => "it is busy",
            Why::Unreachable => "it couldn't be reached",
            Why::Unreadable => "its answer couldn't be read",
        }
    }
}

/// What a lookup came to.
pub struct PeopleFound {
    pub account: u64,
    /// The text it was for, as the lookup had it.
    pub typed: String,
    /// The people, best first; or why none could be asked for.
    pub people: Result<Vec<Address>, Why>,
    /// Whether the organisation may have more than these (`mailcraft_net::graph::People::more`):
    /// an answer that has all there are also answers every longer name that starts with this one.
    /// Not set for a lookup that brought nobody.
    pub more: bool,
    /// The token it took, when one had to be had, and why not when none could be.
    pub renewal: Renewal,
}

impl std::fmt::Debug for PeopleFound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PeopleFound")
            .field("account", &self.account)
            .field("people", &self.people.as_ref().map(Vec::len))
            .field("more", &self.more)
            .field("renewal", &self.renewal)
            .finish_non_exhaustive()
    }
}

/// Do the lookup: renew with `People.Read` when the job holds no token, then ask Graph.
#[cfg(not(target_arch = "wasm32"))]
pub fn run(job: PeopleLookup) -> PeopleFound {
    run_with(job, &mailcraft_net::oauth::refresh_graph_people, &mailcraft_net::graph::find_people)
}

/// [`run`], renewing with `renew` and asking `find` (the tests' own).
#[cfg(not(target_arch = "wasm32"))]
pub fn run_with(
    job: PeopleLookup,
    renew: &dyn Fn(&mailcraft_model::OAuth, &str) -> Result<mailcraft_net::oauth::GraphTokens, mailcraft_net::NetError>,
    find: &dyn Fn(&str, &str, usize) -> Result<mailcraft_net::graph::People, mailcraft_net::NetError>,
) -> PeopleFound {
    let PeopleLookup { account, typed, access, most } = job;
    let (found, renewal) = crate::fetch::with_access_for(access, renew, FOR_PEOPLE, |token| find(token, &typed, most));
    let (people, more) = match found {
        Some(Ok(found)) => (Ok(found.people), found.more),
        Some(Err(e)) => {
            let why = Why::of(&e);
            // (The kind of failure alone. An error's text is a server's or the system's words,
            // and only a refusal's is cleared of what was asked.)
            log::info!("people: Microsoft Graph didn't look the name up: {}", why.word());
            (Err(why), false)
        }
        None => (Err(Why::NoToken), false),
    };
    PeopleFound { account, typed, people, more, renewal }
}
