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
//! ([`crate::sender_warnings::link_targets_whole`]), and joined by as it is written, so that what
//! an organisation has checked at the click is still checked.
//!
//! A copy of the Teams block of an invitation whose "join the meeting" line goes anywhere else is
//! what [`false_join`] and [`false_join_link`] find, for a warning.
//!
//! Everything read here is the message's or the meeting's: data, never instructions. What is
//! looked through is bounded.

use crate::OnlineMeeting;
use crate::sender_warnings::{link_targets_whole, percent_decoded, real_links_written};
use mailcraft_link::WebLink;

/// The hosts of Teams meetings' links, as they are written: nothing under them or beside them.
pub const HOSTS: [&str; 2] = ["teams.microsoft.com", "teams.live.com"];

/// How the path of a Teams meeting's link starts.
const PATHS: [&str; 2] = ["/l/meetup-join/", "/meet/"];

/// How much of a text is looked through for a link to join by.
const MAX_SCAN: usize = 256 * 1024;

/// How many web addresses of a text are looked at: of those that may join a meeting
/// ([`may_join`]), where only they matter.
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
/// Links or URL Defense that stands for one: every link it stands for is one, as it is written
/// there as well as read as a link, and none of them is left out ([`real_links_written`]) (#3038
/// review). A link that goes through no rewriter is judged as it is written too: read as a link, a
/// port it names may be written away.
pub fn goes_to_join_link(url: &str) -> bool {
    !meetings_of(url).is_empty()
}

/// The links to join a Teams meeting by that `url` stands for, when it goes to one
/// ([`goes_to_join_link`]); none otherwise.
fn meetings_of(url: &str) -> Vec<WebLink> {
    let Some(link) = WebLink::parse(url.trim()) else { return Vec::new() };
    let (targets, whole) = real_links_written(link.clone(), url);
    // No rewriter in the way: `url` itself ([`is_join_link`], read once).
    if matches!(targets.as_slice(), [(_, only)] if *only == link) {
        return if written_as_join_link(url) && written_as_join_link(link.as_str()) { vec![link] } else { Vec::new() };
    }
    if whole && targets.iter().all(|(written, link)| is_join_link(written) && is_join_link(link.as_str())) {
        targets.into_iter().map(|(_, link)| link).collect()
    } else {
        Vec::new()
    }
}

/// What tells the meeting `link` joins ([`is_join_link`]) from another: its host and its path,
/// which name the meeting (the thread and the message of a long address, the number of a short
/// one), their escapes read back. Not its query, which says who made it and the passcode. A long
/// and a short address of one meeting have nothing in common to know it by, and count as two.
fn meeting_of(link: &WebLink) -> String {
    let written = link.as_str();
    let rest = written.split_once("://").map_or(written, |(_, rest)| rest);
    let path = rest.split(['?', '#']).next().unwrap_or(rest);
    let named = percent_decoded(path.trim_end_matches('/'));
    // (The path's own words are read in any letter case; what names the meeting is not.)
    let start = PATHS.iter().find_map(|start| {
        let from = named.find('/')?;
        let to = from + start.len();
        named.get(from..to).filter(|p| p.eq_ignore_ascii_case(start)).map(|_| to)
    });
    // One that names no meeting is only ever itself.
    let Some(start) = start.filter(|start| named.len() > *start) else { return written.to_string() };
    let (head, name) = named.split_at_checked(start).unwrap_or((&named, ""));
    head.to_ascii_lowercase() + name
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
    addresses_that(text, |_| true).0
}

/// The [`addresses`] of `text` that `keep` keeps, at most [`MAX_ADDRESSES`] of them, and whether
/// those are all: not when there is one more. The others are passed over and don't count; each
/// character of `text` is still gone through once, however many there are.
fn addresses_that(text: &str, keep: impl Fn(&str) -> bool) -> (Vec<&str>, bool) {
    // (Found by their `://`, which has no letter case: nothing of `text` is copied, which a
    // meeting's description, looked at for each meeting each time the calendar is drawn, would
    // cost (#3038 review).)
    let (mut out, mut from, mut look) = (Vec::new(), 0, 0);
    loop {
        let Some(at) = text.get(look..).and_then(|rest| rest.find(':')).map(|at| look + at) else { return (out, true) };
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
        if address.len() > scheme && keep(address) {
            if out.len() >= MAX_ADDRESSES {
                return (out, false);
            }
            out.push(address);
        }
        from = start.saturating_add(end.max(scheme));
        look = look.max(from);
    }
}

/// Whether `address` may stand for a link to join a Teams meeting by: its host names a Teams host
/// or a link rewriter that is read ([`goes_to_join_link`]), in any letter case. A test that copies
/// nothing.
fn may_join(address: &str) -> bool {
    const NAMES: [&str; 3] = ["teams.", "safelinks", "urldefense"];
    let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
    let host = rest.split(['/', '?', '#']).next().unwrap_or(rest).as_bytes();
    NAMES.iter().any(|name| host.windows(name.len()).any(|part| part.eq_ignore_ascii_case(name.as_bytes())))
}

/// What a text (a meeting's description) says of the Teams meeting it is joined by
/// ([`joined_by`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum JoinedBy {
    /// It holds no link to join a Teams meeting by.
    #[default]
    None,
    /// The link to join by: every such link it holds goes to the one meeting.
    Link(String),
    /// Its links go to different meetings (an earlier invitation quoted in it), or can't be told
    /// to go to the same one: which is meant is the owner's to say, not the first one's.
    Unclear,
    /// It is longer than is looked through ([`MAX_SCAN`]), or has more such links than are looked
    /// at ([`MAX_ADDRESSES`]): what isn't read may go to another meeting, so none is picked.
    Unread,
}

/// The Teams meeting `text` is joined by: that of its addresses that go to one
/// ([`goes_to_join_link`]), when they all go to the same ([`meeting_of`]; each compared as what it
/// stands for). Its link is the first of them, exactly as it is written there: one through Safe
/// Links or URL Defense stays wrapped, so that what an organisation checks at the click is still
/// checked (#3038 review).
pub fn joined_by(text: &str) -> JoinedBy {
    let (mut link, mut meeting) = (None, None::<String>);
    let read = scanned(text);
    // (Most addresses name no Teams host or link rewriter at all, and are passed over at once.)
    let (found, all) = addresses_that(read, may_join);
    for address in found {
        for target in meetings_of(address) {
            let goes_to = meeting_of(&target);
            if meeting.get_or_insert_with(|| goes_to.clone()) != &goes_to {
                return JoinedBy::Unclear;
            }
            link = link.or_else(|| OnlineMeeting::clean_link(address));
        }
    }
    if !all || read.len() < text.len() {
        return JoinedBy::Unread;
    }
    link.map_or(JoinedBy::None, JoinedBy::Link)
}

/// The link to join a Teams meeting by that `text` (a meeting's description) holds, when it holds
/// one and it is clear which ([`joined_by`]).
pub fn join_link_in(text: &str) -> Option<String> {
    match joined_by(text) {
        JoinedBy::Link(link) => Some(link),
        JoinedBy::None | JoinedBy::Unclear | JoinedBy::Unread => None,
    }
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
