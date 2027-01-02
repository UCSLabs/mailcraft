// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Other servers that receive an account's mail, whose `Authentication-Results` the owner said to
//! believe (#2198): a mail filter in front of the account's own server, say, which writes its
//! verdicts under a name (the authserv-id, RFC 8601) that isn't the account's server's. Read by
//! [`crate::auth_results`]. A name is kept as it is compared ([`crate::auth_results::domain`]) and
//! only that exact name is believed, never a name above or under it.
//!
//! Only an account kept in step by IMAP takes them, and not at Microsoft's, which places its own
//! verdict by its own hops. An Exchange server passes mail on inside itself, under names nothing
//! here knows, and those hops can't be told from another server's.

use crate::auth_results::domain;
use crate::{Account, AccountKind, provider};

/// Most servers one account names.
pub const MAX_TRUSTED_SERVERS: usize = 5;

/// Why a list of servers can't be kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrustedServerProblem {
    /// This isn't a server's name.
    NotAName(String),
    /// More than [`MAX_TRUSTED_SERVERS`].
    TooMany,
}

/// `text` as a server's name: a host name with a dot in it, lower case and without a final dot.
fn server_name(text: &str) -> Option<String> {
    let text = text.trim();
    // (`domain` reads what follows an `@`: an address is no server's name.)
    if text.contains('@') {
        return None;
    }
    domain(text).filter(|name| provider::is_domain(name))
}

/// `list` made fit to keep: each a server's name, once. What isn't one is refused, not dropped:
/// the owner typed it. An empty entry is passed over.
pub fn clean_trusted_servers(list: &[String]) -> Result<Vec<String>, TrustedServerProblem> {
    let mut kept: Vec<String> = Vec::new();
    for entry in list {
        if entry.trim().is_empty() {
            continue;
        }
        let name =
            server_name(entry).ok_or_else(|| TrustedServerProblem::NotAName(entry.trim().chars().filter(|c| !c.is_control()).take(80).collect()))?;
        if kept.contains(&name) {
            continue;
        }
        if kept.len() >= MAX_TRUSTED_SERVERS {
            return Err(TrustedServerProblem::TooMany);
        }
        kept.push(name);
    }
    Ok(kept)
}

impl Account {
    /// Whether the owner may name servers for it: one kept in step by IMAP, not at Microsoft's,
    /// and neither a shared mailbox nor an online archive.
    pub fn takes_trusted_servers(&self) -> bool {
        self.kind == AccountKind::Imap && !self.is_shared() && !self.is_archive() && !crate::auth_results::on_exchange_online(self)
    }

    /// The servers named for it that are believed: none for an account that takes none, and of a
    /// list read from a file only those that are names, at most [`MAX_TRUSTED_SERVERS`].
    pub fn trusted_servers(&self) -> Vec<String> {
        if !self.takes_trusted_servers() {
            return Vec::new();
        }
        self.trusted_servers.iter().filter_map(|name| server_name(name)).take(MAX_TRUSTED_SERVERS).collect()
    }

    /// Keep the list read from a file to what can be kept: for an account that takes them the
    /// names that are names, at most [`MAX_TRUSTED_SERVERS`] (a file is anybody's to write);
    /// another's is cut to that many and otherwise kept as it is, never used.
    pub fn clamp_trusted_servers(&mut self) {
        if self.takes_trusted_servers() {
            self.trusted_servers = self.trusted_servers();
        } else {
            self.trusted_servers.truncate(MAX_TRUSTED_SERVERS);
        }
    }
}
