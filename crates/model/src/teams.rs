// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Teams meetings known by their links (#3038).
//!
//! A meeting made with Teams on an Exchange server carries the link to join it by only in its
//! body, and an invitation from anywhere can say it is a Teams meeting. Both come from outside,
//! so a link is taken for a Teams meeting's only when it is one: an `https` address
//! ([`OnlineMeeting::clean_link`]) at exactly `teams.microsoft.com` or `teams.live.com`, whose
//! path is a meeting's (`/l/meetup-join/` or `/meet/`). A link through Microsoft's Safe Links or
//! Proofpoint's URL Defense is judged as the links it stands for, all of them
//! ([`crate::sender_warnings::link_targets_whole`]).
//!
//! A copy of the Teams block of an invitation whose "join the meeting" line goes anywhere else is
//! what [`false_join`] and [`false_join_link`] find, for a warning.
//!
//! Everything read here is the message's or the meeting's: data, never instructions. What is
//! looked through is bounded.

use crate::OnlineMeeting;
use crate::sender_warnings::{link_targets_whole, real_links_written};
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
/// [`HOSTS`], with no port, name or password, whose path is a meeting's, both as it is written and
/// as it is read as a link: `/meet/../` is the root of the host, no meeting's (#3038 review).
pub fn is_join_link(url: &str) -> bool {
    written_as_join_link(url) && WebLink::parse(url.trim()).is_some_and(|link| written_as_join_link(link.as_str()))
}

/// [`is_join_link`] for `url` as it is written.
fn written_as_join_link(url: &str) -> bool {
    let Some(clean) = OnlineMeeting::clean_link(url) else { return false };
    let Some(rest) = clean.get("https://".len()..) else { return false };
    let at = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (Some(host), Some(path)) = (rest.get(..at), rest.get(at..)) else { return false };
    let host = host.to_ascii_lowercase();
    HOSTS.contains(&host.as_str()) && PATHS.iter().any(|start| path.get(..start.len()).is_some_and(|p| p.eq_ignore_ascii_case(start)))
}

/// Whether `url` is the link to join a Teams meeting by ([`is_join_link`]), or a link through Safe
/// Links or URL Defense that stands for one: every link it stands for is one, and none of them is
/// left out ([`link_targets_whole`]) (#3038 review). A link that goes through no rewriter is
/// judged as it is written too: read as a link, a port it names may be written away.
pub fn goes_to_join_link(url: &str) -> bool {
    !join_links(url).is_empty()
}

/// The links `address` stands for, when each is the link to join a Teams meeting by: through Safe
/// Links or URL Defense, all of them, when every one is, as it is written there as well as read as
/// a link, and none is left out (#3038 review); else `address`, read as a link, when it is one
/// ([`is_join_link`]). Empty otherwise.
fn join_links(address: &str) -> Vec<WebLink> {
    let Some(link) = WebLink::parse(address.trim()) else { return Vec::new() };
    let (targets, whole) = real_links_written(link.clone());
    // No rewriter in the way: `address` itself ([`is_join_link`], read once).
    if matches!(targets.as_slice(), [(_, only)] if *only == link) {
        return if written_as_join_link(address) && written_as_join_link(link.as_str()) { vec![link] } else { Vec::new() };
    }
    if whole && !targets.is_empty() && targets.iter().all(|(written, _)| is_join_link(written)) {
        targets.into_iter().map(|(_, link)| link).collect()
    } else {
        Vec::new()
    }
}

/// Whether `host` is one of the [`HOSTS`].
fn is_teams_host(host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    HOSTS.contains(&host.as_str())
}

/// The start of `text` that is looked through: all of it up to [`MAX_SCAN`] bytes, and otherwise
/// up to the last character before that which ends an address ([`ends_address`]), so that no
/// address is read cut in two: the start of one is no link to join by (#3038 review).
fn scanned(text: &str) -> &str {
    if text.len() <= MAX_SCAN {
        return text;
    }
    let mut end = MAX_SCAN;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let head = text.get(..end).unwrap_or("");
    head.rfind(ends_address).and_then(|at| head.get(..at)).unwrap_or("")
}

/// Whether `c` ends a web address written in a text ([`addresses`]).
fn ends_address(c: char) -> bool {
    c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | '\'')
}

/// The web addresses written in `text`, as written: from `http://` or `https://` (in any letter
/// case) to the first space, quote or angle bracket, without the punctuation that ends a
/// sentence. At most [`MAX_ADDRESSES`].
fn addresses(text: &str) -> Vec<&str> {
    // (Found by their `://`, which has no letter case: nothing of `text` is copied, which a
    // meeting's description, looked at for each meeting each time the calendar is drawn, would
    // cost (#3038 review).)
    let (mut out, mut from, mut look) = (Vec::new(), 0, 0);
    while out.len() < MAX_ADDRESSES {
        let Some(at) = text.get(look..).and_then(|rest| rest.find(':')).map(|at| look + at) else { break };
        look = at + 1;
        if at < from || !text.get(at..).is_some_and(|rest| rest.starts_with("://")) {
            continue;
        }
        let named = |scheme: &str| at.checked_sub(scheme.len()).filter(|start| text.get(*start..at).is_some_and(|s| s.eq_ignore_ascii_case(scheme)));
        let Some(start) = named("https").or_else(|| named("http")) else { continue };
        let scheme = at - start + "://".len();
        let written = text.get(start..).unwrap_or("");
        let end = written.find(ends_address).unwrap_or(written.len());
        let address = written.get(..end).unwrap_or("").trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}']);
        if address.len() > scheme {
            out.push(address);
        }
        from = start.saturating_add(end.max(scheme));
        look = look.max(from);
    }
    out
}

/// Whether `address` may stand for a link to join a Teams meeting by: it names a Teams host or a
/// link rewriter that is read ([`join_links`]), in any letter case. A test that copies nothing.
fn may_join(address: &str) -> bool {
    const NAMES: [&str; 3] = ["teams.", "safelinks", "urldefense"];
    let bytes = address.as_bytes();
    NAMES.iter().any(|name| bytes.windows(name.len()).any(|part| part.eq_ignore_ascii_case(name.as_bytes())))
}

/// The link to join a Teams meeting by that `text` (a meeting's description) holds: the first of
/// its addresses that is one ([`is_join_link`]), as the link it stands for when it goes through
/// Safe Links or URL Defense. `None` when it holds none.
pub fn join_link_in(text: &str) -> Option<String> {
    // (Most addresses name no Teams host or link rewriter at all, and are passed over at once.)
    addresses(scanned(text))
        .into_iter()
        .filter(|address| may_join(address))
        .flat_map(join_links)
        .next()
        .and_then(|link| OnlineMeeting::clean_link(link.as_str()))
}

/// The host a copy of a Teams invitation's join line goes to when it is not Teams: `text` names
/// Microsoft Teams, and the address on a line that says "join the meeting" goes to a host that
/// isn't one of the [`HOSTS`] ([`goes_elsewhere`]). `None` when there is no such line, or each
/// such line's address goes to Teams, all of it, or hides where it goes whole (Mimecast's).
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
/// not Teams: through Safe Links naming several, the first that isn't; and when it names Teams
/// but leaves out another link it stands for, which can't be judged (more than are read, or one
/// that can't be read), the Safe Links host itself (#3038 review). A link whose real place is
/// hidden whole (Mimecast's) is not judged: an organisation that has every link rewritten so
/// would see it on each of its real invitations.
fn goes_elsewhere(address: &str) -> Option<String> {
    let (targets, whole) = link_targets_whole(address);
    if let Some(other) = targets.iter().find(|link| !is_teams_host(link.host())) {
        return Some(other.host().to_string());
    }
    if whole || targets.is_empty() {
        return None;
    }
    WebLink::parse(address.trim()).map(|link| link.host().to_string())
}
