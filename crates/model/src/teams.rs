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
//! A copy of the Teams block of an invitation whose "join the meeting" or "Join:" line goes
//! anywhere else is what [`false_join`] and [`false_join_link`] find, for a warning; such a text
//! joins nothing ([`JoinedBy::Elsewhere`]). Its words are read as they are seen
//! ([`crate::confusables::as_seen`]): a character that draws nothing hides none of them.
//!
//! Everything read here is the message's or the meeting's: data, never instructions. What is
//! looked through is bounded.

use crate::OnlineMeeting;
use crate::confusables::seen;
use crate::sender_warnings::{link_targets_whole, percent_decoded, real_links_written};
use mailcraft_link::WebLink;

/// The hosts of Teams meetings' links, as they are written: nothing under them or beside them.
pub const HOSTS: [&str; 2] = ["teams.microsoft.com", "teams.live.com"];

/// Microsoft's other hosts for Teams: its clouds for the United States government and for China,
/// and the web client's new one. A link there is not said to go elsewhere ([`goes_elsewhere`]);
/// neither is it taken for a meeting's in a text, which only one at the [`HOSTS`] is.
const OTHER_HOSTS: [&str; 4] = ["gov.teams.microsoft.us", "dod.teams.microsoft.us", "teams.microsoftonline.cn", "teams.cloud.microsoft"];

/// How the path of a Teams meeting's long address starts.
const LONG: &str = "/l/meetup-join/";

/// How the path of a Teams meeting's link starts.
const PATHS: [&str; 2] = [LONG, "/meet/"];

/// How much of a text is looked through for a link to join by.
const MAX_SCAN: usize = 256 * 1024;

/// How much of what is left of a text after that is looked through for a web link
/// ([`unchecked`]): more than any message a person writes.
const MAX_REST: usize = 16 * 1024 * 1024;

/// How many web addresses of a text are looked at for the link to join by, of those that may join
/// a meeting ([`may_join`]): with more, none is picked ([`JoinedBy::Unread`]). The look for a line
/// that joins somewhere else has no such number, as nothing would say that it was met: it goes
/// through all of what is [`scanned`].
const MAX_ADDRESSES: usize = 200;

/// How many lines of a text are looked at for the line that joins the meeting.
const MAX_LINES: usize = 20_000;

/// What the line of a Teams invitation that joins the meeting says ("Click here to join the
/// meeting", "Join the meeting now"), in lower case.
const JOIN_LINE: &str = "join the meeting";

/// What a Teams invitation names itself, in lower case.
const NAMES_TEAMS: &str = "microsoft teams";

/// The most words the line that opens a Teams block has ("Microsoft Teams meeting", or the same
/// in another language), and the most characters of it, as it is seen, that are looked at.
const HEADING_WORDS: usize = 5;
const MAX_HEADING: usize = 200;

/// The most lines a Teams block has below that line, blank ones not counted.
const BLOCK_LINES: usize = 30;

/// How long a line of underscores is that ends a Teams block: those around it are 80 long, the
/// one inside it 32.
const RULE: usize = 60;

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
/// and a short address of one meeting have nothing in common to know it by: only where they stand
/// says that they are one's ([`in_one_block`]).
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
/// sentence; each with where it starts. Each character of `text` is gone through once, however
/// many there are.
fn addresses(text: &str) -> impl Iterator<Item = (usize, &str)> {
    // (Found by their `://`, which has no letter case: nothing of `text` is copied, which a
    // meeting's description, looked at for each meeting each time the calendar is drawn, would
    // cost (#3038 review).)
    let (mut from, mut look) = (0, 0);
    std::iter::from_fn(move || {
        loop {
            let at = text.get(look..).and_then(|rest| rest.find(':')).map(|at| look + at)?;
            look = at + 1;
            if at < from || !text.get(at..).is_some_and(|rest| rest.starts_with("://")) {
                continue;
            }
            let named =
                |scheme: &str| at.checked_sub(scheme.len()).filter(|start| text.get(*start..at).is_some_and(|s| s.eq_ignore_ascii_case(scheme)));
            let Some(start) = named("https").or_else(|| named("http")) else { continue };
            let scheme = at - start + "://".len();
            let written = text.get(start..).unwrap_or("");
            let end = written.find(ends_address).unwrap_or(written.len());
            let address = written.get(..end).unwrap_or("").trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}']);
            from = start.saturating_add(end.max(scheme));
            look = look.max(from);
            if address.len() > scheme {
                return Some((start, address));
            }
        }
    })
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
    /// It is a copy of a Teams invitation whose join line goes to this host, which isn't Teams
    /// ([`false_join`]): none of its links is one to join by, whatever else it holds.
    Elsewhere(String),
    /// Its links go to different meetings (an earlier invitation quoted in it), or can't be told
    /// to go to the same one: which is meant is the owner's to say, not the first one's.
    Unclear,
    /// It is longer than is looked through ([`MAX_SCAN`]), or has more such links than are looked
    /// at ([`MAX_ADDRESSES`]): what isn't read may go to another meeting, so none is picked.
    Unread,
}

/// The Teams meeting `text` is joined by: that of its addresses that go to one
/// ([`goes_to_join_link`]), when they all go to the same ([`meeting_of`]; each compared as what it
/// stands for; a short and a long one in one Teams block are the same, [`in_one_block`]). Its link
/// is the first of them, exactly as it is written there: one through Safe Links or URL Defense
/// stays wrapped, so that what an organisation checks at the click is still checked. None of them
/// when `text` is a copy of an invitation whose join line goes elsewhere (#3038 review).
pub fn joined_by(text: &str) -> JoinedBy {
    false_join(text).map_or_else(|| by_its_links(text), JoinedBy::Elsewhere)
}

/// [`joined_by`] by the links of `text` alone.
fn by_its_links(text: &str) -> JoinedBy {
    // The meeting its long addresses name and where each stands, and the same of its short ones.
    let (mut long, mut short) = ((None::<String>, Vec::new()), (None::<String>, Vec::new()));
    let mut link = None;
    let read = scanned(text);
    // (Most addresses name no Teams host or link rewriter at all, and are passed over at once.)
    let mut found = addresses(read).filter(|(_, address)| may_join(address));
    for (at, address) in found.by_ref().take(MAX_ADDRESSES) {
        for target in meetings_of(address) {
            let goes_to = meeting_of(&target);
            let is_long = goes_to.find('/').and_then(|path| goes_to.get(path..)).is_some_and(|path| path.starts_with(LONG));
            let (meeting, places) = if is_long { &mut long } else { &mut short };
            if meeting.get_or_insert_with(|| goes_to.clone()) != &goes_to {
                return JoinedBy::Unclear;
            }
            places.push(at);
            link = link.or_else(|| OnlineMeeting::clean_link(address));
        }
    }
    if let ((Some(one), at), (Some(other), and)) = (&long, &short) {
        let host = |meeting: &str| meeting.split('/').next().map(str::to_string);
        if host(one) != host(other) || !in_one_block(read, at, and) {
            return JoinedBy::Unclear;
        }
    }
    if found.next().is_some() || read.len() < text.len() {
        return JoinedBy::Unread;
    }
    link.map_or(JoinedBy::None, JoinedBy::Link)
}

/// The link to join a Teams meeting by that `text` (a meeting's description) holds, when it holds
/// one and it is clear which ([`joined_by`]).
pub fn join_link_in(text: &str) -> Option<String> {
    // (Its links first: most texts have none, and no more of them is read then.)
    match by_its_links(text) {
        JoinedBy::Link(link) => false_join(text).is_none().then_some(link),
        _ => None,
    }
}

/// Whether one of the places `one` and one of the places `other` in `text` stand in the same Teams
/// block ([`blocks`]). Today's block names its meeting twice, by a short address to join by and by
/// a long one further down, and nothing in the two says so but that (#3038 review).
fn in_one_block(text: &str, one: &[usize], other: &[usize]) -> bool {
    let blocks = blocks(text, |line| heading(line).is_some());
    let block_of =
        |at: &usize| blocks.partition_point(|block| block.start <= *at).checked_sub(1).filter(|i| blocks.get(*i).is_some_and(|b| b.contains(at)));
    let first: Vec<usize> = one.iter().filter_map(block_of).collect();
    other.iter().filter_map(block_of).any(|block| first.contains(&block))
}

/// Where the Teams blocks of `text` are: each from a line that `opens` one to the next such line,
/// to a line of underscores as long as those around it ([`RULE`]), or to [`BLOCK_LINES`] lines
/// below it. In order, from the first [`MAX_LINES`] lines.
fn blocks(text: &str, opens: impl Fn(&str) -> bool) -> Vec<std::ops::Range<usize>> {
    let mut found = Vec::new();
    // Where the block that is open starts, and how many lines it has so far.
    let mut open: Option<(usize, usize)> = None;
    let mut at = 0;
    for line in text.split_inclusive('\n').take(MAX_LINES) {
        let said = line.trim_matches(|c: char| c.is_whitespace() || c == '>');
        if opens(said) {
            found.extend(open.map(|(from, _)| from..at));
            open = Some((at, 0));
        } else if let Some((from, lines)) = open.filter(|_| seen(said.char_indices()).any(|(_, c)| c != ' ')) {
            let ends = lines >= BLOCK_LINES || (said.len() >= RULE && said.bytes().all(|b| b == b'_'));
            found.extend(ends.then_some(from..at));
            open = (!ends).then_some((from, lines + 1));
        }
        at += line.len();
    }
    found.extend(open.map(|(from, _)| from..at));
    found
}

/// The words of `line`, in lower case, when it is one that names a Teams block: a few words with
/// Microsoft Teams among them, and an address after them or not ("Microsoft Teams meeting",
/// "Microsoft Teams Need help?<https://...>").
fn heading(line: &str) -> Option<Vec<String>> {
    let said = line.split('<').next().unwrap_or(line);
    let said = said.find("http").and_then(|at| said.get(..at)).unwrap_or(said);
    if !says(said, "teams") {
        return None;
    }
    let said: String = seen(said.char_indices()).take(MAX_HEADING + 1).map(|(_, c)| c).collect();
    if said.chars().count() > MAX_HEADING {
        return None;
    }
    let words: Vec<String> = said.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    // (Written without a space around it in some languages.)
    let names = words.iter().zip(words.iter().skip(1)).any(|(a, b)| a.ends_with("microsoft") && b.starts_with("teams"));
    (names && words.len() <= HEADING_WORDS).then_some(words)
}

/// Whether `line` opens a Teams block in English, whose join line is looked for: nothing but the
/// words of such a line, so that a sentence that only speaks of Teams opens none.
fn names_a_meeting(line: &str) -> bool {
    heading(line).is_some_and(|words| words.iter().all(|w| matches!(w.as_str(), "microsoft" | "teams" | "meeting" | "need" | "help")))
}

/// Whether a line of `text` holds `words` (in lower case, at most 32 characters), in any ASCII
/// letter case, as it is seen ([`seen`]: what draws nothing left out, blanks of any kind and
/// number as one space; #3038 review). Nothing of `text` is copied: a meeting's description is
/// read so each time the calendar is drawn.
fn says(text: &str, words: &str) -> bool {
    let words = words.as_bytes();
    let Some(whole) = words.len().checked_sub(1).and_then(|last| 1u32.checked_shl(u32::try_from(last).ok()?)) else { return false };
    text.split('\n').any(|line| {
        // Which of the starts of `words` the characters read so far end with: bit n for the first
        // n + 1 of them.
        let mut ends = 0u32;
        seen(line.char_indices()).any(|(_, c)| {
            let mut may = (ends << 1) | 1;
            ends = 0;
            while may != 0 {
                let n = may.trailing_zeros();
                may &= may - 1;
                if words.get(n as usize).is_some_and(|w| c.eq_ignore_ascii_case(&char::from(*w))) {
                    ends |= 1 << n;
                }
            }
            ends & whole != 0
        })
    })
}

/// What `line` says after "Join:", when it says that and nothing before it, in any letter case, as
/// it is seen ([`seen`]).
fn after_join(line: &str) -> Option<&str> {
    let mut said = seen(line.char_indices()).skip_while(|(_, c)| !c.is_alphanumeric());
    if !"join".chars().all(|letter| said.next().is_some_and(|(_, c)| c.eq_ignore_ascii_case(&letter))) {
        return None;
    }
    let (at, _) = said.find(|(_, c)| *c != ' ').filter(|(_, c)| *c == ':')?;
    line.get(at + 1..)
}

/// The address `said` starts with when that is written without its `https://` ("evil.example/x",
/// "www.evil.example"), as an HTML message's link may be shown.
fn bare_address(said: &str) -> Option<String> {
    let written = said.trim_start().split(ends_address).next().unwrap_or("");
    let (host, path) = written.split_at_checked(written.find('/').unwrap_or(written.len()))?;
    let named = host.rsplit_once('.').is_some_and(|(_, last)| last.len() > 1 && last.bytes().all(|b| b.is_ascii_alphabetic()));
    let is_one = named && (!path.is_empty() || host.get(.."www.".len()).is_some_and(|www| www.eq_ignore_ascii_case("www.")));
    is_one.then(|| format!("https://{written}"))
}

/// The host a copy of a Teams invitation's join line goes to when it is not Teams: `text` names
/// Microsoft Teams, and the address on a line that says "join the meeting", or "Join:" in a Teams
/// block ([`blocks`]), goes to a host that isn't Teams' ([`goes_elsewhere`]). `None` when there is
/// no such line, or each such line's address goes to Teams, all of it, or hides where it goes
/// whole (Mimecast's).
pub fn false_join(text: &str) -> Option<String> {
    let text = scanned(text);
    if !says(text, NAMES_TEAMS) {
        return None;
    }
    let join_lines = text.lines().take(MAX_LINES).filter(|line| says(line, JOIN_LINE));
    let elsewhere = |line: &str| addresses(line).find_map(|(_, address)| goes_elsewhere(address));
    join_lines.map(elsewhere).find_map(|host| host).or_else(|| {
        let blocks = blocks(text, names_a_meeting);
        let lines = blocks.into_iter().filter_map(|block| text.get(block)).flat_map(str::lines);
        lines.filter_map(after_join).find_map(|said| {
            let bare = bare_address(said).and_then(|address| goes_elsewhere(&address));
            bare.or_else(|| elsewhere(said))
        })
    })
}

/// What of a text [`false_join`] could not look at ([`unchecked`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unchecked {
    /// Some of it, in which no web link was found.
    Text,
    /// Some of it, with a web link in it.
    Link,
}

/// What of `text` [`false_join`] could not look at, when that is worth a word: it is longer than
/// is looked through ([`looked_through`]), and what is left of it holds a web link, or what was
/// looked at names Microsoft Teams. `None` for a text looked at whole, and for a long one with
/// neither. Of what is left, [`MAX_REST`] bytes are looked through for a link, once each; of
/// one longer still it can't be said that it holds none, so it counts as [`Unchecked::Text`].
pub fn unchecked(text: &str) -> Option<Unchecked> {
    let read = looked_through(text);
    let rest = text.get(read.len()..).unwrap_or("").trim_start();
    if rest.is_empty() {
        return None;
    }
    let mut end = rest.len().min(MAX_REST);
    while !rest.is_char_boundary(end) {
        end -= 1;
    }
    if rest.get(..end).is_some_and(holds_web_link) {
        return Some(Unchecked::Link);
    }
    (end < rest.len() || says(read, NAMES_TEAMS)).then_some(Unchecked::Text)
}

/// The start of `text` that [`false_join`] looks through: its first [`MAX_LINES`] lines of what
/// [`scanned`] leaves of it.
pub fn looked_through(text: &str) -> &str {
    let read = scanned(text);
    let lines: usize = read.split_inclusive('\n').take(MAX_LINES).map(str::len).sum();
    read.get(..lines).unwrap_or(read)
}

/// Whether `text` holds a web address, one the window makes a link of (`http://`, `https://` or
/// `www.` and a letter or a digit after it, in any letter case). Each byte is gone through once.
fn holds_web_link(text: &str) -> bool {
    let bytes = text.as_bytes();
    let ends_with = |at: usize, word: &str| {
        let from = at.checked_sub(word.len())?;
        let is_word = bytes.get(from..at).is_some_and(|w| w.eq_ignore_ascii_case(word.as_bytes()));
        (is_word && from.checked_sub(1).and_then(|before| bytes.get(before)).is_none_or(|b| !b.is_ascii_alphanumeric())).then_some(())
    };
    let starts_host = |at: usize| bytes.get(at).is_some_and(|b| b.is_ascii_alphanumeric() || !b.is_ascii());
    bytes.iter().enumerate().any(|(at, byte)| match byte {
        b':' => {
            bytes.get(at..at.saturating_add(3)).is_some_and(|mark| mark == b"://")
                && ends_with(at, "https").or_else(|| ends_with(at, "http")).is_some()
                && (starts_host(at.saturating_add(3)) || bytes.get(at.saturating_add(3)) == Some(&b'['))
        }
        b'.' => ends_with(at, "www").is_some() && starts_host(at.saturating_add(1)),
        _ => false,
    })
}

/// The host a link of a message that names Microsoft Teams (`names_teams`) goes to, when the
/// link's text says "join the meeting" and it doesn't go to Teams: [`false_join`] for the links
/// of an HTML message, each its text and where it goes.
pub fn false_join_link<'a>(names_teams: bool, links: impl IntoIterator<Item = (&'a str, &'a str)>) -> Option<String> {
    if !names_teams {
        return None;
    }
    // (As many as there are: the message's links are counted when they are gathered.)
    let joining = links.into_iter().filter(|(text, _)| says(text, JOIN_LINE));
    joining.map(|(_, href)| href).find_map(goes_elsewhere)
}

/// Whether `text` names Microsoft Teams, in its first [`MAX_SCAN`] bytes.
pub fn names_teams(text: &str) -> bool {
    says(scanned(text), NAMES_TEAMS)
}

/// Whether `address` is a web address whose real place can be read and is Teams, all of it: more
/// than not being known to go elsewhere ([`goes_elsewhere`]), which one that hides where it goes
/// isn't either.
pub(crate) fn goes_to_teams(address: &str) -> bool {
    !link_targets_whole(address).0.is_empty() && goes_elsewhere(address).is_none()
}

/// The host `address` goes to, when that is a web address whose real place can be read and is
/// not Teams: through Safe Links naming several, the first that isn't; and when it names Teams
/// but leaves out another link it stands for, which can't be judged (more than are read, or one
/// that can't be read), the Safe Links host itself (#3038 review). A link whose real place is
/// hidden whole (Mimecast's) is not judged: an organisation that has every link rewritten so
/// would see it on each of its real invitations.
pub(crate) fn goes_elsewhere(address: &str) -> Option<String> {
    let (targets, whole) = link_targets_whole(address);
    let is_other_cloud = |host: &str| OTHER_HOSTS.iter().any(|other| host.trim_end_matches('.').eq_ignore_ascii_case(other));
    if let Some(other) = targets.iter().find(|link| !is_teams_host(link.host()) && !is_other_cloud(link.host())) {
        return Some(other.host().to_string());
    }
    if whole || targets.is_empty() {
        return None;
    }
    WebLink::parse(address.trim()).map(|link| link.host().to_string())
}
