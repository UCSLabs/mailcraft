// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Pictures that are there to tell the sender that a message was opened, not to be seen (#1559):
//! those of an address a mailing service says it counts openings by (`trackers.txt`), and those
//! of a pixel or two.

use std::sync::LazyLock;

use mailcraft_link::WebLink;

/// The services' addresses, one a line: how is said at its top.
static LIST: &str = include_str!("trackers.txt");

/// Most tracking pictures of one message that are told apart.
pub(crate) const MAX_TRACKERS: usize = 200;

struct Entry {
    /// A host, `.host` for it and every host under it, or `*` for any: services answer under
    /// their customers' names too.
    host: &'static str,
    /// What the address goes on with after the host.
    start: &'static str,
    /// The parameters its query has too: `name=value`, or `name=` whatever its value.
    query: Vec<&'static str>,
}

impl Entry {
    /// Whether an address at `host` that goes on with `rest` is of this one.
    fn holds(&self, host: &str, rest: &str) -> bool {
        let there = match self.host.strip_prefix('.') {
            Some(under) => host.strip_suffix(under).is_some_and(|rest| rest.is_empty() || rest.ends_with('.')),
            None => self.host == "*" || self.host == host,
        };
        let has = |word: &&str| {
            let query = rest.split_once('?').map_or("", |(_, query)| query);
            query.split(['&', '#']).any(|said| if word.ends_with('=') { said.starts_with(*word) } else { said == *word })
        };
        // (An address may leave its first slash out before a query.)
        there && (rest.starts_with(self.start) || (self.start == "/" && !rest.starts_with('/'))) && self.query.iter().all(has)
    }
}

static ENTRIES: LazyLock<Vec<Entry>> = LazyLock::new(|| entries(LIST));

fn entries(list: &'static str) -> Vec<Entry> {
    let entry = |line: &'static str| {
        let mut words = line.split_ascii_whitespace();
        Some(Entry { host: words.next().filter(|word| !word.starts_with('#'))?, start: words.next()?, query: words.collect() })
    };
    list.lines().filter_map(entry).collect()
}

/// Whether the address of a picture on the web is one a service counts openings by.
pub fn is_tracker(url: &str) -> bool {
    parts(url).is_some_and(|(host, rest)| ENTRIES.iter().any(|entry| entry.holds(&host, rest)))
}

/// The host of an address on the web, and what follows it.
fn parts(url: &str) -> Option<(String, &str)> {
    let host = WebLink::parse(url)?.host().trim_end_matches('.').to_string();
    let rest = after_scheme(url)?;
    Some((host, rest.get(rest.find(['/', '?', '#']).unwrap_or(rest.len())..)?))
}

/// What an address on the web says after its scheme.
pub(crate) fn after_scheme(url: &str) -> Option<&str> {
    ["https://", "http://"].iter().find_map(|scheme| url.get(..scheme.len()).filter(|s| s.eq_ignore_ascii_case(scheme)).and(url.get(scheme.len()..)))
}

#[cfg(test)]
#[path = "trackers_tests.rs"]
mod tests;
