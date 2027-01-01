// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The people of the owner's organisation a name being typed could be, for the suggestions under
//! To, Cc and Bcc (#2886).
//!
//! `GET /me/people?$search="…"` asks Microsoft Graph's People API, which ranks by how much the owner
//! has to do with each: the owner's own mail and contacts, and, asked for with
//! `X-PeopleQuery-QuerySources: Mailbox,Directory`, the organisation's directory too (colleagues
//! the owner has never written to, and distribution lists). It takes `People.Read`, which the owner
//! gives on a page of its own ([`crate::oauth::sign_in_for_people`]); nothing is ever written.
//!
//! What goes to Graph is the start of the name being typed and nothing else, and none of it, nor
//! any of the answer, goes into a log line. The answer is hostile JSON like everything else from a
//! server: it is capped, a name is one line without control or format characters, an address is a
//! mailbox's own (`local@domain`, nothing that could carry it out of a header), and a person with
//! no such address is not suggested. A refusal is said by its status alone: Graph's own name for
//! it is left out, as a short name could come back inside one.

use mailcraft_model::Address;
use serde_json::Value;

use super::{ASK_TIMEOUT, Doing, Graph, nonsense, text};
use crate::{NetError, http};

const PEOPLE: &str = "/v1.0/me/people";
/// What is asked for of each person: no more comes down than is used.
const PEOPLE_FIELDS: &str = "displayName,scoredEmailAddresses";
/// The sources searched: the owner's own mail and contacts, and the organisation's directory.
const SOURCES: (&str, &str) = ("X-PeopleQuery-QuerySources", "Mailbox,Directory");
/// The most people asked for at once, whatever the caller asks.
pub const MAX_SUGGESTED: usize = 25;
/// The longest start of a name that is sent, in characters: more than any name.
pub const MAX_TYPED: usize = 64;
/// The largest answer that is read: twenty-five people are a few kilobytes.
const MAX_ANSWER: usize = 256 * 1024;
/// Most entries read from the answer, and addresses from each entry, whatever it says.
const MAX_ENTRIES: usize = 100;
const MAX_ADDRESSES: usize = 16;
/// The longest name kept, in characters.
const MAX_NAME: usize = 128;

/// What of `typed` goes to Graph: one line without control or format characters, without the
/// quotation marks and backslashes that would end or escape the search's own quotes, trimmed, at
/// most [`MAX_TYPED`] characters. `None` when nothing is left.
pub fn search_text(typed: &str) -> Option<String> {
    let line = mailcraft_names::incoming(typed, MAX_TYPED)?;
    let kept: String = line.chars().filter(|c| !matches!(c, '"' | '\\')).collect();
    let kept = kept.trim();
    (!kept.is_empty()).then(|| kept.to_string())
}

/// Who an answer had.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct People {
    /// The people, best first, each once by address.
    pub people: Vec<Address>,
    /// Whether the organisation may have more than these: the answer was as long as was asked
    /// for, or said that it goes on. Counted on what Graph sent, before anybody was left out of
    /// it (a person with no address, one named twice), so that an answer is never taken for all
    /// there are when it was only all that could be shown.
    pub more: bool,
}

/// (How many, and nothing of who: a log line never names a person.)
impl std::fmt::Debug for People {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("People").field("people", &self.people.len()).field("more", &self.more).finish()
    }
}

/// The people of the owner's organisation, and of the owner's own mail and contacts, whose name or
/// address starts with `typed`, best first, `most` at most (no more than [`MAX_SUGGESTED`]), for the
/// owner of `token` (an access token for Graph with `People.Read`). Each once, by address. Nothing
/// is asked when nothing of `typed` is left to send ([`search_text`]).
pub fn find_people(token: &str, typed: &str, most: usize) -> Result<People, NetError> {
    find_people_at(&super::graph_base(), token, typed, most)
}

/// [`find_people`] from Graph at `base`.
pub(super) fn find_people_at(base: &str, token: &str, typed: &str, most: usize) -> Result<People, NetError> {
    let most = most.clamp(1, MAX_SUGGESTED);
    let Some(search) = search_text(typed) else { return Ok(People::default()) };
    let graph = Graph::at(base, token)?;
    let quoted = format!("\"{search}\"");
    let top = most.to_string();
    let query = http::form(&[("$search", quoted.as_str()), ("$top", top.as_str()), ("$select", PEOPLE_FIELDS)]);
    let reply = graph.ask(&graph.url(&format!("{PEOPLE}?{query}")), "GET", &[SOURCES], None, ASK_TIMEOUT, MAX_ANSWER)?;
    // (A 403 is the permission the owner gives on a page of its own: said as what it is. Nothing of
    // what was typed comes back in the error, nor goes into the log line about it: the refusal is
    // said by its status alone, without the name Graph gives it (`error.code`). That name is
    // checked for an echo of what was sent by runs of eight characters, so a name shorter than
    // that, written back inside one by a careless server, would have passed: #2886 review.)
    if reply.status != 200 {
        let bare = http::Reply { body: Vec::new(), ..reply };
        return Err(graph.refusal(Doing::People, &bare, &search));
    }
    let json = serde_json::from_slice::<Value>(&reply.body).ok().filter(Value::is_object);
    let Some(json) = json else { return Err(nonsense("Microsoft Graph's answer isn't the JSON it should be")) };
    // (No list at all is no answer: taken for nobody, it would be kept, and the name not asked
    // for again.)
    let Some(people) = people_of(&json, most) else { return Err(nonsense("Microsoft Graph's answer has no list of people")) };
    // (How many, and nothing of who: the log never names a person.)
    log::debug!("people: {} suggested from the organisation", people.people.len());
    Ok(people)
}

/// The people in an answer (`{"value": [{"displayName": "…", "scoredEmailAddresses":
/// [{"address": "…"}]}]}`), in its order, each once by address, `most` at most. A person's
/// address is the first of theirs that is a mailbox's own; one with none is left out. There may
/// be more ([`People::more`]) when it lists as many as were asked for, whoever of them is then
/// left out, and when it names a next page: only a list shorter than was asked for, with no page
/// after it, is all there are. `None` when it has no list: that is no answer, not nobody.
///
/// An address is checked as one that is written in a header, not as one that names a mailbox in
/// a URL ([`mailcraft_model::mail_address`]): it becomes a recipient, and `ada/news@example.org`
/// is somebody too.
pub(super) fn people_of(answer: &Value, most: usize) -> Option<People> {
    let mut people: Vec<Address> = Vec::new();
    let listed = answer.get("value").and_then(Value::as_array)?;
    let more = listed.len() >= most || answer.get("@odata.nextLink").is_some_and(|next| !next.is_null());
    for entry in listed.iter().take(MAX_ENTRIES).filter(|entry| entry.is_object()) {
        if people.len() >= most {
            break;
        }
        let addresses = entry.get("scoredEmailAddresses").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let email = addresses.iter().take(MAX_ADDRESSES).find_map(|scored| mailcraft_model::mail_address(text(scored, "address")));
        let Some(email) = email else { continue };
        if people.iter().any(|known| known.email.eq_ignore_ascii_case(&email)) {
            continue;
        }
        let name = mailcraft_names::incoming(text(entry, "displayName"), MAX_NAME).filter(|name| !name.eq_ignore_ascii_case(&email));
        people.push(Address::new(name.unwrap_or_default(), email));
    }
    Some(People { people, more })
}
