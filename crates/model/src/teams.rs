// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Teams meetings known by their links (#3038).
//!
//! A meeting made with Teams on an Exchange server carries the link to join it by only in its
//! body, and an invitation from anywhere can say it is a Teams meeting. Both come from outside,
//! so a link is taken for a Teams meeting's only when it is one: an `https` address
//! ([`OnlineMeeting::clean_link`]) at exactly `teams.microsoft.com` or `teams.live.com`, whose
//! path is a meeting's (`/l/meetup-join/` or `/meet/`). A link through Microsoft's Safe Links or
//! Proofpoint's URL Defense is judged as the link it stands for
//! ([`crate::sender_warnings::link_targets`]).
//!
//! A copy of the Teams block of an invitation whose "join the meeting" line goes anywhere else is
//! what [`false_join`] and [`false_join_link`] find, for a warning.
//!
//! Everything read here is the message's or the meeting's: data, never instructions. What is
//! looked through is bounded.

use crate::OnlineMeeting;
use crate::sender_warnings::{link_targets, whole_link_targets};
use mailcraft_link::WebLink;

/// The hosts of Teams meetings' links, as they are written: nothing under them or beside them.
pub const HOSTS: [&str; 2] = ["teams.microsoft.com", "teams.live.com"];

/// How the path of a Teams meeting's link starts.
const PATHS: [&str; 2] = ["/l/meetup-join/", "/meet/"];

/// How much of a text is looked through for a link to join by.
const MAX_SCAN: usize = 256 * 1024;

/// How many web addresses of a text are looked at.
const MAX_ADDRESSES: usize = 200;

/// How many lines of a text are looked at for the line that joins the meeting.
const MAX_LINES: usize = 20_000;

/// What the line of a Teams invitation that joins the meeting says ("Click here to join the
/// meeting", "Join the meeting now"), in lower case.
const JOIN_LINE: &str = "join the meeting";

/// What a Teams invitation names itself, in lower case.
const NAMES_TEAMS: &str = "microsoft teams";

/// Whether `url` is the link to join a Teams meeting by: an `https` address at one of the
/// [`HOSTS`], with no port, name or password, whose path is a meeting's.
pub fn is_join_link(url: &str) -> bool {
    let Some(clean) = OnlineMeeting::clean_link(url) else { return false };
    let Some(rest) = clean.get("https://".len()..) else { return false };
    let at = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (Some(host), Some(path)) = (rest.get(..at), rest.get(at..)) else { return false };
    let host = host.to_ascii_lowercase();
    HOSTS.contains(&host.as_str()) && PATHS.iter().any(|start| path.get(..start.len()).is_some_and(|p| p.eq_ignore_ascii_case(start)))
}

/// Whether `url` is the link to join a Teams meeting by ([`is_join_link`]), or a link through Safe
/// Links or URL Defense that stands for one: every link it stands for is one, and none of them is
/// left out ([`whole_link_targets`]) (#3038 review). A link that goes through no rewriter is
/// judged only as it is written: read as a link, a port it names may be written away.
pub fn goes_to_join_link(url: &str) -> bool {
    if is_join_link(url) {
        return true;
    }
    let Some(targets) = whole_link_targets(url) else { return false };
    !targets.is_empty() && !is_itself(url, &targets) && targets.iter().all(|link| is_join_link(link.as_str()))
}

/// Whether `targets`, the links `address` stands for ([`link_targets`]), are just `address`
/// itself: no rewriter is in the way.
fn is_itself(address: &str, targets: &[WebLink]) -> bool {
    matches!(targets, [only] if WebLink::parse(address.trim()).is_some_and(|own| own == *only))
}

/// The links `address` stands for that are each the link to join a Teams meeting by: through Safe
/// Links or URL Defense, each one that is; else `address`, read as a link, when it is one as it
/// is written ([`is_join_link`]).
fn join_links(address: &str) -> Vec<WebLink> {
    let targets = link_targets(address);
    if is_itself(address, &targets) {
        return if is_join_link(address) { targets } else { Vec::new() };
    }
    targets.into_iter().filter(|link| is_join_link(link.as_str())).collect()
}

/// Whether `host` is one of the [`HOSTS`].
fn is_teams_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    HOSTS.contains(&host.as_str())
}

/// The start of `text` that is looked through: at most [`MAX_SCAN`] bytes, cut at a character.
fn scanned(text: &str) -> &str {
    if text.len() <= MAX_SCAN {
        return text;
    }
    let mut end = MAX_SCAN;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or("")
}

/// The web addresses written in `text`, as written: from `http://` or `https://` (in any letter
/// case) to the first space, quote or angle bracket, without the punctuation that ends a
/// sentence. At most [`MAX_ADDRESSES`].
fn addresses(text: &str) -> Vec<&str> {
    // (Lower case in ASCII only: each byte stays where it was, so a place in one is a place in
    // the other.)
    let lower = text.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while out.len() < MAX_ADDRESSES {
        let Some(rest) = lower.get(from..) else { break };
        let Some(at) = rest.find("http") else { break };
        let start = from + at;
        let tail = lower.get(start..).unwrap_or("");
        let scheme = if tail.starts_with("https://") {
            "https://".len()
        } else if tail.starts_with("http://") {
            "http://".len()
        } else {
            from = start + "http".len();
            continue;
        };
        let written = text.get(start..).unwrap_or("");
        let end = written.find(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | '\'')).unwrap_or(written.len());
        let address = written.get(..end).unwrap_or("").trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}']);
        if address.len() > scheme {
            out.push(address);
        }
        from = start + end.max(scheme);
    }
    out
}

/// The link to join a Teams meeting by that `text` (a meeting's description) holds: the first of
/// its addresses that is one ([`is_join_link`]), as the link it stands for when it goes through
/// Safe Links or URL Defense. `None` when it holds none.
pub fn join_link_in(text: &str) -> Option<String> {
    let text = scanned(text);
    // (Most descriptions name no Teams host at all, and are passed over at once.)
    let lower = text.to_ascii_lowercase();
    if !HOSTS.iter().any(|host| lower.contains(host)) && !lower.contains("safelinks") && !lower.contains("urldefense") {
        return None;
    }
    addresses(text).into_iter().flat_map(join_links).next().and_then(|link| OnlineMeeting::clean_link(link.as_str()))
}

/// The host a copy of a Teams invitation's join line goes to when it is not Teams: `text` names
/// Microsoft Teams, and the address on a line that says "join the meeting" goes to a host that
/// isn't one of the [`HOSTS`]. `None` when there is no such line, or each such line's address
/// goes to Teams, or where it goes can't be read (a link rewriter that hides it).
pub fn false_join(text: &str) -> Option<String> {
    let text = scanned(text);
    if !text.to_ascii_lowercase().contains(NAMES_TEAMS) {
        return None;
    }
    let join_lines = text.lines().take(MAX_LINES).filter(|line| line.to_ascii_lowercase().contains(JOIN_LINE));
    join_lines.flat_map(addresses).find_map(goes_elsewhere)
}

/// The host a link of a message that names Microsoft Teams (`names_teams`) goes to, when the
/// link's text says "join the meeting" and it doesn't go to Teams: [`false_join`] for the links
/// of an HTML message, each its text and where it goes.
pub fn false_join_link<'a>(names_teams: bool, links: impl IntoIterator<Item = (&'a str, &'a str)>) -> Option<String> {
    if !names_teams {
        return None;
    }
    let joining = links.into_iter().take(MAX_ADDRESSES).filter(|(text, _)| text.to_ascii_lowercase().contains(JOIN_LINE));
    joining.map(|(_, href)| href).find_map(goes_elsewhere)
}

/// Whether `text` names Microsoft Teams, in its first [`MAX_SCAN`] bytes.
pub fn names_teams(text: &str) -> bool {
    scanned(text).to_ascii_lowercase().contains(NAMES_TEAMS)
}

/// The host `address` goes to, when that is a web address whose real place can be read and is
/// not Teams: through Safe Links naming several, the first that isn't (#3038 review).
fn goes_elsewhere(address: &str) -> Option<String> {
    link_targets(address).into_iter().find(|link| !is_teams_host(link.host())).map(|link| link.host().to_string())
}
