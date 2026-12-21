// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The host's side of keeping an account's calendars and contacts in step with a CalDAV and
//! CardDAV server (#209): what to ask (`sync.davRequest`), what came back (`sync.applyDav`), what
//! was changed here and goes up (`sync.davChanges`) and what the server made of it
//! (`sync.applyDavUploaded`). As for every server the engine does no I/O with it: a host with
//! sockets (`mailcraft_net::dav`) does the part in between.
//!
//! **Calendars down (D5).** `sync.davRequest` says per collection what the host asks: the sync
//! token or change tag kept at the last complete read, and what is here already (by address and
//! ETag), so that only what is new or changed is fetched, and a read that stopped short goes on
//! where it stopped. `sync.applyDav`
//! takes the answer in: the calendars of the account's homes (each a calendar here, read-only until
//! changes are sent up, D6) and each collection's changed resources. A resource is one `VCALENDAR`;
//! `mailcraft_ical` reads it into events (a single event, or a series with the days it skips and
//! its changed occurrences as events of their own, as for a subscribed calendar), each kept under
//! the resource's address and ETag (`Origin::id`, `Origin::change_key`; a changed occurrence under
//! the address and `#` and its own mark). The document itself is kept as it came
//! ([`crate::dav_raw`], ADR 0026).
//!
//! Everything the answer says is hostile: an address must be on an origin of the account's homes
//! and inside the collection it was read from; counts, sizes and texts are capped; a token or
//! change tag moves only with a read that went to its end (or, for changes, to the end of a page
//! that was taken in whole), and only when every change in it was taken in here; and a read made
//! under settings that have changed since is not taken in at all.
//!
//! **Nothing the server still has is removed here.** A resource goes only on the server's own
//! word: a change that says it is gone, or a whole listing of its collection
//! ([`DavRead::members`](mailcraft_model::DavRead::members)) that doesn't name it; a calendar only
//! when a whole listing of the homes doesn't. A read that stopped short, a time range, a
//! recurrence worked out here or a document that isn't a whole calendar never removes anything.
//! Where the server's copy and a change here meet, the server's wins (v1): nothing here is
//! changed yet, so nothing waits.
//!
//! The commands are the host's, never an agent's, and disabled while [`Session::dav_enabled`] is off.

use std::collections::{HashMap, HashSet};

use mailcraft_model::dav_down::{MAX_ACCOUNT_RESOURCES, MAX_ACCOUNT_TEXT, MAX_CHANGES, MAX_DAV_TASKS, MAX_KNOWN, MAX_READ, MAX_RESOURCES};
use mailcraft_model::remote::MAX_KEY;
use mailcraft_model::{
    Calendar, DavAsk, DavAskCollection, DavChange, DavCollectionState, DavDownload, DavKnown, DavListing, DavProblem, DavRead, DavReadState,
    DavServer, Event, Id, Mailbox, Origin, Rights, Task, origin_of,
};
use serde_json::{Value, json};

use super::{bad, fail};
use crate::{CmdError, CmdResult, CommandSpec, Session};

/// What the commands that send changes up say while they have nothing to do yet.
const NOT_YET: &str = "Changes to calendars and contacts on a server are not sent yet in this version.";

/// A look at the account's calendars (which it has) is repeated after this many seconds.
const RELIST_AFTER: i64 = 3_600;
/// A resource the server gave no ETag for is read again after this many seconds: nothing else
/// shows that it changed.
const REREAD_AFTER: i64 = 86_400;
/// At most this many resources an account is remembered by in [`Session::dav_seen`].
const MAX_SEEN: usize = 50_000;

/// A resource read in that no event here names by its ETag ([`Session::dav_seen`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The collection it is in.
    pub collection: String,
    /// The ETag it came with (empty: none).
    pub etag: String,
    /// When it was read (Unix seconds).
    pub at: i64,
    /// It gave no event here (a to-do, or a document that isn't a calendar).
    pub bare: bool,
}
/// Most events one resource is taken to hold (a series with its changed occurrences).
pub(super) const MAX_PER_RESOURCE: usize = 1_000;
/// Most calendars a mailbox has (as for those made elsewhere).
pub(crate) const MAX_CALENDARS: usize = 200;
/// Longest line (a title, a place, a name, a category) and note kept of a server's event, and
/// most categories, attendees and skipped days: as for a subscribed calendar.
const MAX_LINE: usize = 500;
const MAX_NOTE: usize = 100_000;
const MAX_CATEGORIES: usize = 50;
const MAX_ATTENDEES: usize = 500;
const MAX_EXCEPTIONS: usize = 5_000;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("sync.davRequest", "Send/Receive Calendars and Contacts Server", "Send / Receive", request)
            .pure()
            .params(r#"{"account"?: number, "skip"?: [number] (accounts to pass over), "relist"?: bool (look for calendars that came or went now), "contacts"?: bool (the account's contacts server, its address books, in place of its calendars: one read in the last quarter of an hour is passed over unless `account` names it)} — answers what a host should read from an account's calendar server: its homes, the calendars known with their sync token, change tag and what is here (by address and ETag), and the settings the read is made under (`server`, handed back in the download). Answers {"ask": DavAsk} or {"ask": null} when no account has one."#)
            .when(available),
        CommandSpec::new("sync.applyDav", "Apply Calendars and Contacts Server", "Send / Receive", apply)
            .pure()
            .params(r#"{"result": DavDownload} — takes in what a host read from a calendar server: the calendars its homes list, and each collection's changed or gone resources. Refused, and nothing taken in, when the download was read under settings that have changed since. Answers {"added", "updated", "removed", "calendars", "skipped", "problem", "wait", "messages": [string]}."#)
            .when(super::dav_account::switched_on),
        CommandSpec::new("sync.davChanges", "Calendar and Contacts Changes to Send", "Send / Receive", changes)
            .pure()
            .params(r#"{"account"?: number} — answers what was changed here that a host should send to an account's calendar and contacts server. Not built yet: it refuses."#)
            .when(available),
        CommandSpec::new("sync.applyDavUploaded", "Apply Uploaded Calendar and Contacts Changes", "Send / Receive", uploaded)
            .pure()
            .params(r#"{"result": DavUploaded} — takes in what a calendar and contacts server made of changes sent to it. Not built yet: it refuses."#)
            .when(super::dav_account::switched_on),
    ]
}

/// Why the commands are out of reach, when they are: the feature is switched off, or no account
/// has a calendar and contacts server.
fn available(s: &Session) -> Option<&'static str> {
    super::dav_account::switched_on(s).or_else(|| {
        if s.mailbox.accounts.iter().any(|a| a.dav.is_some() && a.may_have_dav()) {
            None
        } else {
            Some("no account has a calendar and contacts server")
        }
    })
}

fn supports_vevent(components: &[String]) -> bool {
    components.is_empty() || components.iter().any(|c| c == "VEVENT")
}

fn supports_vtodo(components: &[String]) -> bool {
    components.is_empty() || components.iter().any(|c| c == "VTODO")
}

fn changes(_: &mut Session, _: &Value) -> CmdResult {
    Err(fail(NOT_YET))
}

fn uploaded(_: &mut Session, _: &Value) -> CmdResult {
    Err(fail(NOT_YET))
}

/// The account has no calendar server any more, or another one, or fewer homes: what it gave in
/// `collections` goes (its calendars, their events, its address books, their contacts and the
/// documents kept as they came), and the homes are listed afresh. What its other collections gave
/// stays, while the account has any. Nothing else of the account is touched: what a Graph sign-in gave it
/// (calendars, events, to-dos, contacts) and what waits to be sent to it stay, as does whatever
/// was made here.
pub(super) fn forget_account(s: &mut Session, account: Id, collections: &[String]) {
    let some_stay = s.mailbox.account(account).and_then(|a| a.dav.as_ref()).is_some_and(|d| !d.collections.is_empty());
    if some_stay {
        forget_asked(s, account);
        if let Some(seen) = s.dav_seen.get_mut(&account) {
            seen.retain(|_, r| !collections.contains(&r.collection));
        }
        if let Some(backfill) = s.dav_task_backfill.get_mut(&account) {
            for col in collections {
                backfill.remove(col);
            }
        }
    } else {
        forget_server(s, account);
    }
    let hrefs: HashSet<&str> = collections.iter().map(String::as_str).collect();
    let followed: Vec<Id> =
        s.mailbox.calendars.iter().filter(|c| c.origin.account == account && hrefs.contains(c.origin.id.as_str())).map(|c| c.id).collect();
    let followed_set: HashSet<Id> = followed.iter().copied().collect();
    let events: HashSet<Id> = s
        .mailbox
        .events
        .values()
        .filter(|e| followed_set.contains(&e.calendar) && e.origin.account == account && !e.origin.id.is_empty())
        .map(|e| e.id)
        .collect();
    for id in &events {
        let _ = s.mailbox.remove_event(*id);
    }
    s.mailbox.event_changes.retain(|c| !(c.account == account && events.contains(&c.event)));
    // A calendar with something of the owner's left in it becomes the mailbox's own. And one
    // calendar of the mailbox's own always stays, for new events to go in (as `calendar.remove`
    // keeps one): a subscribed copy of a calendar on the web is not one.
    let in_use: HashSet<Id> = s.mailbox.events.values().map(|e| e.calendar).filter(|c| followed_set.contains(c)).collect();
    let mut stays: Vec<Id> = followed.iter().copied().filter(|id| in_use.contains(id)).collect();
    let own_elsewhere = s
        .mailbox
        .calendars
        .iter()
        .any(|c| !followed_set.contains(&c.id) && super::remote::keeper(&s.mailbox, &c.origin).is_none() && !c.is_subscribed());
    if stays.is_empty()
        && !own_elsewhere
        && let Some(first) = followed.first()
    {
        stays.push(*first);
    }
    for c in s.mailbox.calendars.iter_mut().filter(|c| stays.contains(&c.id)) {
        c.origin = Origin::default();
        c.rights = Rights::default();
    }
    s.mailbox.calendars.retain(|c| !followed_set.contains(&c.id) || stays.contains(&c.id));
    let books = super::dav_contacts::forget_books(s, account, &hrefs);
    let gone = s.mailbox.account(account).is_none_or(|a| a.dav.is_none());
    let at = |id: &str| gone && mailcraft_model::remote::at_address(id);
    let keeps_graph_tasks = s.mailbox.account(account).is_some_and(|a| a.keeps_tasks());
    let task_ids: Vec<Id> = s
        .mailbox
        .tasks
        .values()
        .filter(|t| {
            t.origin.account == account
                && (hrefs.contains(t.list.as_str()) || at(&t.list) || (t.origin.id.is_empty() && t.list.is_empty() && !keeps_graph_tasks))
        })
        .map(|t| t.id)
        .collect();
    let mut tasks_changed = false;
    for id in task_ids {
        let has_remote_id = s.mailbox.task(id).is_some_and(|t| !t.origin.id.is_empty());
        if has_remote_id {
            if s.mailbox.remove_task_quietly(id).is_ok() {
                tasks_changed = true;
            }
        } else if let Ok(t) = s.mailbox.task_mut(id) {
            t.origin = Origin::default();
            t.list.clear();
            t.synced = None;
            tasks_changed = true;
        }
    }
    let gone_before = s.mailbox.task_gone.len();
    s.mailbox.task_gone.retain(|g| !(g.account == account && (hrefs.contains(g.list.as_str()) || at(&g.list) || at(&g.id))));
    if s.mailbox.task_gone.len() != gone_before {
        tasks_changed = true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if some_stay {
        sweep(s, account, s.path.clone().as_deref());
    }
    if !followed.is_empty() || books || tasks_changed {
        s.dirty = true;
        s.mailbox_changed();
    }
}

/// The account's calendars here that are from its calendar server, whatever its settings say it has: an
/// undo can bring one back that they have no room for.
pub(super) fn calendars_here(mailbox: &Mailbox, account: Id) -> Vec<String> {
    let here = mailbox.calendars.iter().filter(|c| c.origin.account == account && !c.is_subscribed() && super::remote::from_dav(mailbox, c));
    here.map(|c| c.origin.id.clone()).collect()
}

/// The account's CalDAV task lists here, whatever its settings say it has: an undo or stale
/// state can leave tasks or tombstones whose list is no longer in `dav.collections`.
pub(super) fn task_lists_here(mailbox: &Mailbox, account: Id) -> Vec<String> {
    let mut out: Vec<String> = mailbox
        .tasks
        .values()
        .filter(|t| t.origin.account == account && mailcraft_model::remote::at_address(&t.list))
        .map(|t| t.list.clone())
        .chain(mailbox.task_gone.iter().filter(|g| g.account == account && mailcraft_model::remote::at_address(&g.list)).map(|g| g.list.clone()))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// What the session knows of the account's calendar server goes, whatever becomes of what it gave:
/// a read asked for before this is not taken in (even when the settings come back as they were),
/// when it was listed, asked and what it was seen to have are forgotten, and the documents kept
/// as they came are dropped. Every path that drops an account's settings comes here (#2419).
pub(super) fn forget_server(s: &mut Session, account: Id) {
    forget_asked(s, account);
    s.dav_seen.remove(&account);
    s.dav_task_backfill.remove(&account);
    s.dav_contacts.forget(account);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(place) = s.mailbox_place() {
        crate::dav_raw::drop_all(&place, account);
    }
}

/// A read asked for before this is not taken in, and the homes are listed afresh at the next one.
fn forget_asked(s: &mut Session, account: Id) {
    let generation = s.dav_generation.entry(account).or_default();
    *generation = generation.wrapping_add(1);
    s.dav_listed.remove(&account);
    s.dav_asked.remove(&account);
}

/// The part of an item's key that is its resource's address.
fn resource_of(key: &str) -> &str {
    key.split('#').next().unwrap_or(key)
}

// ---- asking ---------------------------------------------------------------------------------

fn request(s: &mut Session, v: &Value) -> CmdResult {
    if v.get("contacts").and_then(Value::as_bool).unwrap_or(false) {
        return super::dav_contacts::request(s, v);
    }
    let wanted = v.get("account").and_then(Value::as_u64);
    // Accounts the host is not to be asked about now (waiting out a back-off, or refused).
    let skip: HashSet<u64> =
        v.get("skip").and_then(Value::as_array).map(|list| list.iter().take(1_000).filter_map(Value::as_u64).collect()).unwrap_or_default();
    // The account whose server was asked longest ago (or never): each has its turn.
    let account = s
        .mailbox
        .accounts
        .iter()
        .filter(|a| {
            a.may_have_dav()
                && a.dav.as_ref().is_some_and(|d| !d.calendar_homes.is_empty())
                && wanted.is_none_or(|id| id == a.id)
                && !skip.contains(&a.id)
        })
        .min_by_key(|a| (s.dav_asked.get(&a.id).map_or(i64::MIN, |(at, _)| *at), a.id))
        .ok_or_else(|| fail("no account has a calendar server"))?;
    let Some(server) = account.dav.as_ref() else { return Err(fail("no account has a calendar server")) };
    let now = s.now();
    let listed = s.dav_listed.get(&account.id).copied().unwrap_or(0);
    let relist = v.get("relist").and_then(Value::as_bool).unwrap_or(false);
    let calendars: Vec<&DavCollectionState> = server.collections.iter().filter(|c| !c.contacts).take(DavServer::MAX_COLLECTIONS).collect();
    let list_homes = relist || calendars.is_empty() || now.saturating_sub(listed) >= RELIST_AFTER || listed > now;
    // (Only a collection with a calendar here is read: one that found no room is never fetched.)
    let held: HashSet<&str> = s.mailbox.calendars.iter().filter(|c| c.origin.account == account.id).map(|c| c.origin.id.as_str()).collect();
    let mut collections: Vec<DavAskCollection> = calendars
        .iter()
        .filter(|state| held.contains(state.href.as_str()) || supports_vtodo(&state.components))
        .map(|state| {
            let needs_task_init = supports_vtodo(&state.components) && !state.tasks_synced;
            DavAskCollection {
                href: state.href.clone(),
                sync_token: if needs_task_init { String::new() } else { state.sync_token.clone() },
                ctag: if needs_task_init { String::new() } else { state.ctag.clone() },
                known: Vec::new(),
            }
        })
        .collect();
    // (Each calendar in its turn is the first: one that uses up what a run brings, every time,
    // keeps none of the others waiting for good.)
    let times = s.dav_asked.get(&account.id).map_or(0, |(_, times)| *times);
    let first = times.checked_rem(collections.len()).unwrap_or(0);
    collections.rotate_left(first);
    // What is here, by collection, in one look at the events: a read (and one that goes on after a
    // read that stopped short) fetches only what is new or changed. A resource the server gave no
    // ETag for is left out once a day, so that it is read again.
    let by_calendar: HashMap<Id, usize> = s
        .mailbox
        .calendars
        .iter()
        .filter(|c| c.origin.account == account.id)
        .filter_map(|c| collections.iter().position(|ask| ask.href == c.origin.id).map(|at| (c.id, at)))
        .collect();
    let read_in = s.dav_seen.get(&account.id);
    // (Without an ETag, a resource is read again once a day.)
    let due = |href: &str, etag: &str| {
        etag.is_empty() && read_in.and_then(|f| f.get(href)).is_none_or(|r| now.saturating_sub(r.at) >= REREAD_AFTER || r.at > now)
    };
    let mut seen: Vec<HashSet<&str>> = vec![HashSet::new(); collections.len()];
    // What was read in without giving an event here: it is here too, as far as fetching goes. It
    // is named first: a new version that gave no event (a document that can't be read) is what
    // the server has now, not the event kept of the version before, which would otherwise be
    // fetched again at every run.
    let needs_task_init: Vec<bool> = collections
        .iter()
        .map(|ask| {
            server.collections.iter().find(|c| !c.contacts && c.href == ask.href).is_some_and(|c| supports_vtodo(&c.components) && !c.tasks_synced)
        })
        .collect();
    let backfill = s.dav_task_backfill.get(&account.id);
    let by_href: HashMap<String, usize> = collections.iter().enumerate().map(|(at, c)| (c.href.clone(), at)).collect();
    let col_hrefs: Vec<String> = collections.iter().map(|c| c.href.clone()).collect();
    let backfill_match = |at: usize, href: &str, etag: &str| {
        col_hrefs
            .get(at)
            .and_then(|col_href| backfill.and_then(|b| b.get(col_href.as_str())).and_then(|m| m.get(href)))
            .is_some_and(|seen| seen == etag)
    };
    for (href, r) in read_in.into_iter().flatten().filter(|(_, r)| r.bare) {
        let Some(&at) = by_href.get(r.collection.as_str()) else { continue };
        let needs_init = needs_task_init.get(at).copied().unwrap_or(false);
        let in_backfill = needs_init && backfill_match(at, href, &r.etag);
        if needs_init && !in_backfill {
            continue;
        }
        let (Some(ask), Some(seen)) = (collections.get_mut(at), seen.get_mut(at)) else { continue };
        if ask.known.len() < MAX_KNOWN && seen.insert(href.as_str()) && !due(href, &r.etag) {
            ask.known.push(DavKnown { href: href.clone(), etag: r.etag.clone() });
        }
    }
    for event in s.mailbox.events.values().filter(|e| e.origin.account == account.id && !e.origin.id.is_empty()) {
        let (Some(&at), href) = (by_calendar.get(&event.calendar), resource_of(&event.origin.id)) else { continue };
        let needs_init = needs_task_init.get(at).copied().unwrap_or(false);
        let in_backfill = needs_init && backfill_match(at, href, &event.origin.change_key);
        if needs_init && !in_backfill {
            continue;
        }
        let (Some(ask), Some(seen)) = (collections.get_mut(at), seen.get_mut(at)) else { continue };
        if href.is_empty() || ask.known.len() >= MAX_KNOWN || !seen.insert(href) {
            continue;
        }
        let etag = &event.origin.change_key;
        if !due(href, etag) {
            ask.known.push(DavKnown { href: href.to_string(), etag: etag.clone() });
        }
    }
    for task in s.mailbox.tasks.values().filter(|t| t.origin.account == account.id && !t.origin.id.is_empty() && !t.list.is_empty()) {
        let Some(&at) = by_href.get(task.list.as_str()) else { continue };
        let href = resource_of(&task.origin.id);
        let needs_init = needs_task_init.get(at).copied().unwrap_or(false);
        let etag = &task.origin.change_key;
        let in_backfill = needs_init && backfill_match(at, href, etag);
        if needs_init && !in_backfill {
            continue;
        }
        let (Some(ask), Some(seen)) = (collections.get_mut(at), seen.get_mut(at)) else { continue };
        if href.is_empty() || ask.known.len() >= MAX_KNOWN || !seen.insert(href) {
            continue;
        }
        if !due(href, etag) {
            ask.known.push(DavKnown { href: href.to_string(), etag: etag.clone() });
        }
    }
    let ask = DavAsk {
        account: account.id,
        email: account.email.trim().to_string(),
        username: if server.username.trim().is_empty() { account.email.trim().to_string() } else { server.username.trim().to_string() },
        trusted: server.trusted.clone(),
        homes: server.calendar_homes.clone(),
        contacts: false,
        list_homes,
        server: server.identity(&account.email),
        collections,
        no_room: s.mailbox.calendars.len() >= MAX_CALENDARS,
        generation: s.dav_generation.get(&account.id).copied().unwrap_or(0),
        writes: Vec::new(),
    };
    // (After every other, even within one second.)
    let turn = now.max(s.dav_asked.values().map(|(at, _)| *at).max().map_or(i64::MIN, |last| last.saturating_add(1)));
    s.dav_asked.insert(ask.account, (turn, times.wrapping_add(1)));
    Ok(json!({"ask": ask}))
}

// ---- taking in ------------------------------------------------------------------------------

/// What a download came to.
#[derive(Default)]
pub(super) struct Took {
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub calendars: usize,
    pub skipped: usize,
    /// Something found no room here (events, their text, or a calendar).
    pub full: bool,
    /// What the owner should hear, a line each.
    pub messages: Vec<String>,
}

/// Whether `href` is a resource inside `collection` on the same origin: the collection's address
/// is a prefix of it at a segment, with something after, and no dot segment (plain or escaped) in
/// what follows. (The host resolves addresses already; this is the engine's own look, as a
/// download is a command's parameter too.)
pub(crate) fn within(collection: &str, href: &str) -> bool {
    let (Some(a), Some(b)) = (origin_of(collection), origin_of(href)) else { return false };
    if a != b || href.len() > MAX_KEY || href.contains(['#', '\\', ' ']) || href.chars().any(char::is_control) {
        return false;
    }
    let prefix = if collection.ends_with('/') { collection.to_string() } else { format!("{collection}/") };
    let Some(rest) = href.strip_prefix(prefix.as_str()) else { return false };
    let path = rest.split('?').next().unwrap_or("");
    !path.is_empty()
        && path.split('/').all(|seg| {
            let seg = seg.to_ascii_lowercase();
            seg != "." && seg != ".." && seg != "%2e" && seg != "%2e%2e" && seg != ".%2e" && seg != "%2e."
        })
}

/// Whether `raw` is a whole `VCALENDAR`: it begins with one and ends it. A document cut short, an
/// error page or nothing at all says nothing of what the resource holds, and is not taken to say
/// that its events are gone.
fn whole_calendar(raw: &str) -> bool {
    let mut lines = raw.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty());
    lines.next().is_some_and(|l| l.eq_ignore_ascii_case("BEGIN:VCALENDAR"))
        && lines.next_back().is_some_and(|l| l.eq_ignore_ascii_case("END:VCALENDAR"))
}

fn apply(s: &mut Session, v: &Value) -> CmdResult {
    let download = v.get("result").cloned().ok_or_else(|| bad("`result` is required"))?;
    // (Nothing of the parameter in the error: it is the server's text, and may be logged.)
    let download: DavDownload = serde_json::from_value(download).map_err(|_| bad("`result` is not what a calendar server's read brings"))?;
    let took = if download.contacts { super::dav_contacts::take_in(s, &download)? } else { take_in(s, &download)? };
    // (What the engine found full is said, unless the host has something worse to say.)
    let problem = if took.full && matches!(download.problem, DavProblem::None | DavProblem::Limits) { DavProblem::Full } else { download.problem };
    Ok(json!({
        "added": took.added, "updated": took.updated, "removed": took.removed, "calendars": took.calendars,
        "skipped": took.skipped.saturating_add(download.skipped as usize),
        "problem": serde_json::to_value(problem).unwrap_or(Value::Null),
        "wait": download.wait.min(600), "messages": took.messages,
    }))
}

/// The documents kept as they came, for one taking-in: the account's folder is listed at the
/// first need, and once.
struct Docs<'a> {
    file: Option<&'a std::path::Path>,
    account: Id,
    store: Option<raw::Store>,
}

impl Docs<'_> {
    fn store(&mut self) -> Option<&mut raw::Store> {
        let file = self.file?;
        Some(self.store.get_or_insert_with(|| raw::Store::open(file, self.account)))
    }
}

/// The account a download is for and its servers' settings, when it was read under those it has.
pub(super) fn settings_of(s: &Session, download: &DavDownload) -> Result<(Id, DavServer), CmdError> {
    let owner = super::remote::owner(&s.mailbox, download.account, &download.email)?;
    let account = owner.id;
    let server = owner.dav.clone().ok_or_else(|| fail("this account has no calendar server"))?;
    // A read made under other settings (another user name, server or certificate) is the old
    // server's: nothing of it is taken in, before anything is touched.
    if download.server != server.identity(&owner.email) {
        return Err(fail("this read was made under the calendar server's earlier settings"));
    }
    // And one asked for before the settings were put away or changed, even if they are as they
    // were again: what it knew of the account was forgotten since.
    if download.generation != s.dav_generation.get(&account).copied().unwrap_or(0) {
        return Err(fail("this read was made under the calendar server's earlier settings"));
    }
    Ok((account, server))
}

fn take_in(s: &mut Session, download: &DavDownload) -> Result<Took, CmdError> {
    let (account, server) = settings_of(s, download)?;
    let mut took = Took::default();
    let offset_at = super::remote::offset_of(s);
    let now = s.now();
    let file = s.path.clone();
    let mut docs = Docs { file: file.as_deref(), account, store: None };
    let mut changed = false;
    let homes = server.home_origins();
    let ok_collection = |href: &str| DavServer::check_home(href).is_ok() && origin_of(href).is_some_and(|o| homes.contains(&o));

    if let Some(listing) = &download.listing {
        changed |= take_listing(s, account, listing, &ok_collection, &mut took, file.as_deref());
        if listing.complete {
            s.dav_listed.insert(account, now);
        }
    }
    // (Counted once: each read adds to it. What waits to be sent is looked at once, too. Not what
    // the account has from another server, Microsoft's say.)
    let calendars: HashSet<Id> =
        s.mailbox.calendars.iter().filter(|c| c.origin.account == account && super::remote::from_dav(&s.mailbox, c)).map(|c| c.id).collect();
    let mut room = s
        .mailbox
        .events
        .values()
        .filter(|e| calendars.contains(&e.calendar) && e.origin.account == account && !e.origin.id.is_empty())
        .fold(Room::default(), |r, e| Room { total: r.total.saturating_add(1), text: r.text.saturating_add(text_size(e)) });
    let mut dav_tasks = 0usize;
    for t in s.mailbox.tasks.values().filter(|t| t.origin.account == account && !t.origin.id.is_empty() && s.mailbox.is_dav_task(t)) {
        dav_tasks = dav_tasks.saturating_add(1);
        room.total = room.total.saturating_add(1);
        room.text = room.text.saturating_add(task_text_size(t));
    }
    let pending: HashSet<Id> = s.mailbox.event_changes.iter().map(|c| c.event).collect();
    let mut reads = 0usize;
    let mut done: HashSet<&str> = HashSet::new();
    for read in &download.collections {
        // (A collection read twice in one download is taken in once.)
        if !done.insert(read.href.as_str()) {
            took.skipped += 1;
            continue;
        }
        let Some(state) =
            s.mailbox.account(account).and_then(|a| a.dav.as_ref()).and_then(|d| d.collections.iter().find(|c| c.href == read.href)).cloned()
        else {
            took.skipped += 1;
            continue;
        };
        if state.contacts || !ok_collection(&state.href) || read.state != DavReadState::Read {
            continue;
        }
        reads += 1;
        if reads > DavServer::MAX_COLLECTIONS {
            break;
        }
        let calendar = s.mailbox.calendars.iter().find(|c| c.origin.account == account && c.origin.id == state.href).map(|c| c.id);
        let vtodo = supports_vtodo(&state.components);
        if calendar.is_none() && !vtodo {
            took.skipped += 1;
            continue;
        }
        let mut read_in = ReadIn { changed: false, all: true };
        let mut partly_hrefs: HashSet<String> = HashSet::new();
        if let Some(calendar) = calendar {
            let to = Target { account, calendar, collection: &state.href, now, pending: &pending };
            let ev_in = take_read(s, to, read, &offset_at, &mut docs, &mut room, &mut partly_hrefs, &mut took);
            read_in.changed |= ev_in.changed;
            read_in.all &= ev_in.all;
        }
        if vtodo {
            let needs_init = !state.tasks_synced;
            let task_in = take_tasks_read(
                s,
                account,
                &state.href,
                now,
                calendar.is_some(),
                needs_init,
                read,
                &offset_at,
                &mut docs,
                &mut room,
                &mut dav_tasks,
                &mut partly_hrefs,
                &mut took,
            );
            read_in.changed |= task_in.changed;
            read_in.all &= task_in.all;
        }
        if !partly_hrefs.is_empty() {
            for e in s.mailbox.events.values_mut().filter(|e| e.origin.account == account && partly_hrefs.contains(resource_of(&e.origin.id))) {
                std::sync::Arc::make_mut(e).origin.change_key.clear();
            }
            for t in s.mailbox.tasks.values_mut().filter(|t| t.origin.account == account && partly_hrefs.contains(resource_of(&t.origin.id))) {
                std::sync::Arc::make_mut(t).origin.change_key.clear();
            }
            for href in &partly_hrefs {
                forget_seen(s, account, href);
                if let Some(backfill) = s.dav_task_backfill.get_mut(&account).and_then(|b| b.get_mut(&state.href)) {
                    backfill.remove(href);
                }
            }
        }
        changed |= read_in.changed;
        // The state moves with what was taken in, and only when all of it was: a change that
        // found no room here is asked for again, from where the token was.
        if !read_in.all {
            continue;
        }
        let token = if read.sync_token.chars().count() <= DavServer::MAX_TOKEN { read.sync_token.clone() } else { String::new() };
        let tag = if read.ctag.chars().count() <= DavServer::MAX_TOKEN { read.ctag.clone() } else { String::new() };
        if let Some(d) = s.mailbox.account_mut(account)?.dav.as_mut()
            && let Some(c) = d.collections.iter_mut().find(|c| c.href == read.href && !c.contacts)
        {
            let new_ctag = if read.complete { tag } else { c.ctag.clone() };
            // (A read that stopped short with nothing to go on from leaves the token where it
            // was: asked again from there, the server answers as it did, and nothing is lost.)
            let token = if read.complete || !token.is_empty() { token } else { c.sync_token.clone() };
            let mark_tasks_synced = read.complete && supports_vtodo(&c.components) && !c.tasks_synced;
            if c.sync_token != token || c.ctag != new_ctag || mark_tasks_synced {
                (c.sync_token, c.ctag) = (token, new_ctag);
                if mark_tasks_synced {
                    c.tasks_synced = true;
                }
                changed = true;
            }
        }
        if read.complete
            && let Some(backfill) = s.dav_task_backfill.get_mut(&account)
        {
            backfill.remove(&read.href);
        }
    }
    if changed || took.added + took.updated + took.removed + took.calendars > 0 {
        s.dirty = true;
        s.mailbox_changed();
    }
    if download.problem != DavProblem::None {
        // (Nothing that names the account or the server.)
        log::info!("a calendar server's read ended early: {:?}", download.problem);
    }
    Ok(took)
}

/// The calendars the homes list: each is one here, read-only. Whether anything changed. A
/// calendar the server no longer lists goes only when the listing is whole: it said it went to
/// its end, nothing was capped, and every calendar in it was taken in here.
fn take_listing(
    s: &mut Session,
    account: Id,
    listing: &DavListing,
    ok_collection: &dyn Fn(&str) -> bool,
    took: &mut Took,
    file: Option<&std::path::Path>,
) -> bool {
    let mut changed = false;
    let mut whole =
        listing.complete && !listing.capped && listing.calendars.len().saturating_add(listing.task_lists.len()) <= DavServer::MAX_COLLECTIONS;
    let mut listed: Vec<&mailcraft_model::DavCalendar> = Vec::new();
    let mut listed_tasks: Vec<&mailcraft_model::DavCalendar> = Vec::new();
    for calendar in listing.calendars.iter().take(DavServer::MAX_COLLECTIONS) {
        let events = supports_vevent(&calendar.components);
        let todos = supports_vtodo(&calendar.components);
        if !ok_collection(&calendar.href) {
            // (Never to be held here: but it is a calendar, so the listing is not all there is.)
            took.skipped += 1;
            whole = false;
        } else if events && listed.iter().all(|l| l.href != calendar.href) {
            listed.push(calendar);
        } else if !events && todos && listed.iter().all(|l| l.href != calendar.href) && listed_tasks.iter().all(|l| l.href != calendar.href) {
            listed_tasks.push(calendar);
        }
    }
    for task_list in listing.task_lists.iter().take(DavServer::MAX_COLLECTIONS) {
        if !ok_collection(&task_list.href) {
            took.skipped += 1;
            whole = false;
        } else if listed.iter().all(|l| l.href != task_list.href) && listed_tasks.iter().all(|l| l.href != task_list.href) {
            listed_tasks.push(task_list);
        }
    }
    if whole {
        // What the server no longer lists goes (first, so that a calendar that replaces one finds
        // its room), with its events and their documents.
        let keep: HashSet<&str> = listed.iter().chain(listed_tasks.iter()).map(|l| l.href.as_str()).collect();
        let states = s.mailbox.account(account).and_then(|a| a.dav.as_ref()).into_iter().flat_map(|d| &d.collections);
        // (Also a calendar that an undo brought back without its state, for which there was no room.
        // Only one at an address under the homes' servers: no other server names its calendars so.)
        let here = s.mailbox.calendars.iter().filter(|c| c.origin.account == account && !c.is_subscribed() && ok_collection(&c.origin.id));
        let gone: HashSet<String> = states
            .filter(|c| !c.contacts)
            .map(|c| &c.href)
            .chain(here.map(|c| &c.origin.id))
            .filter(|href| !keep.contains(href.as_str()))
            .cloned()
            .collect();
        let pending: HashSet<Id> = s.mailbox.event_changes.iter().map(|c| c.event).collect();
        for href in gone {
            let tasks: Vec<Id> =
                s.mailbox.tasks.values().filter(|t| t.origin.account == account && t.list == href && !t.origin.id.is_empty()).map(|t| t.id).collect();
            if !drop_calendar_events(s, account, &href, &pending, took) {
                continue;
            }
            for task in tasks {
                if s.mailbox.remove_task_quietly(task).is_ok() {
                    took.removed += 1;
                }
            }
            if let Ok(a) = s.mailbox.account_mut(account)
                && let Some(d) = a.dav.as_mut()
            {
                d.collections.retain(|c| c.href != href);
            }
            if let Some(read_in) = s.dav_seen.get_mut(&account) {
                read_in.retain(|_, r| r.collection != href);
            }
            if let Some(backfill) = s.dav_task_backfill.get_mut(&account) {
                backfill.remove(&href);
            }
            s.mailbox.task_gone.retain(|g| !(g.account == account && g.list == href));
            if s.view.task_list.as_deref() == Some(href.as_str()) && s.view.task_list_account.is_none_or(|a| a == account) {
                s.view.task_list = None;
                s.view.task_list_account = None;
            }
            took.calendars += 1;
            changed = true;
        }
    }
    for item in &listed {
        // (No control or format character, as for an event's title.)
        let name: String = mailcraft_names::incoming(&item.name, mailcraft_model::MAX_NAME).unwrap_or_default();
        let name = if name.trim().is_empty() { "Calendar".to_string() } else { name.trim().to_string() };
        // A calendar the mailbox has no room for is not kept, so never read (`DavAsk::no_room`),
        // and that is said.
        let here = s.mailbox.calendars.iter().any(|c| c.origin.account == account && c.origin.id == item.href);
        if !here && s.mailbox.calendars.len() >= MAX_CALENDARS {
            took.skipped += 1;
            took.full = true;
            continue;
        }
        let Ok(a) = s.mailbox.account_mut(account) else { return changed };
        let Some(d) = a.dav.as_mut() else { return changed };
        let room = d.collections.len() < DavServer::MAX_COLLECTIONS;
        match d.collections.iter_mut().find(|c| c.href == item.href) {
            Some(c) => {
                let components: Vec<String> = item.components.iter().take(16).cloned().collect();
                let had_vtodo = supports_vtodo(&c.components);
                let has_vtodo = supports_vtodo(&components);
                if (&c.name, c.color, c.read_only, &c.components) != (&name, item.color, item.read_only, &components) {
                    (c.name, c.color, c.read_only, c.components) = (name.clone(), item.color, item.read_only, components);
                    if had_vtodo != has_vtodo {
                        c.tasks_synced = false;
                    }
                    changed = true;
                }
                if had_vtodo && !has_vtodo {
                    let task_ids: Vec<Id> = s
                        .mailbox
                        .tasks
                        .values()
                        .filter(|t| t.origin.account == account && t.list == item.href && !t.origin.id.is_empty())
                        .map(|t| t.id)
                        .collect();
                    for id in task_ids {
                        if s.mailbox.remove_task_quietly(id).is_ok() {
                            took.removed += 1;
                            changed = true;
                        }
                    }
                    let had_gone = s.mailbox.task_gone.len();
                    s.mailbox.task_gone.retain(|g| !(g.account == account && g.list == item.href));
                    changed |= s.mailbox.task_gone.len() != had_gone;
                    if let Some(backfill) = s.dav_task_backfill.get_mut(&account) {
                        backfill.remove(&item.href);
                    }
                    if s.view.task_list.as_deref() == Some(item.href.as_str()) && s.view.task_list_account.is_none_or(|a| a == account) {
                        s.view.task_list = None;
                        s.view.task_list_account = None;
                    }
                }
            }
            None if room => {
                d.collections.push(DavCollectionState {
                    href: item.href.clone(),
                    name: name.clone(),
                    color: item.color,
                    read_only: item.read_only,
                    components: item.components.iter().take(16).cloned().collect(),
                    ..Default::default()
                });
                changed = true;
            }
            None => {
                took.skipped += 1;
                continue;
            }
        }
        // The calendar here. Read-only for now: nothing is sent up yet.
        let mailbox = &mut s.mailbox;
        match mailbox.calendars.iter().position(|c| c.origin.account == account && c.origin.id == item.href) {
            Some(at) => {
                if let Some(c) = mailbox.calendars.get_mut(at) {
                    let color = item.color.unwrap_or(c.color);
                    if (&c.name, c.color, c.rights) != (&name, color, Rights::Read) {
                        (c.name, c.color, c.rights) = (name.clone(), color, Rights::Read);
                        took.calendars += 1;
                    }
                }
            }
            None if mailbox.calendars.len() < MAX_CALENDARS => {
                // (Read from the start, whatever one before it was read up to: its state may have
                // been kept when that calendar went, as 0.17.1 could.)
                if let Some(d) = mailbox.account_mut(account).ok().and_then(|a| a.dav.as_mut())
                    && let Some(c) = d.collections.iter_mut().find(|c| c.href == item.href)
                {
                    c.sync_token.clear();
                    c.ctag.clear();
                }
                let color = item.color.unwrap_or_else(|| super::calendar::next_color(mailbox));
                let id = mailbox.alloc_id();
                let origin = Origin { account, id: item.href.clone(), ..Default::default() };
                mailbox.calendars.push(Calendar { id, name, color, visible: true, origin, rights: Rights::Read, ..Default::default() });
                took.calendars += 1;
            }
            None => took.skipped += 1,
        }
    }
    let mut dropped_calendar = false;
    let pending: HashSet<Id> = s.mailbox.event_changes.iter().map(|c| c.event).collect();
    for item in &listed_tasks {
        let name: String = mailcraft_names::incoming(&item.name, mailcraft_model::MAX_NAME).unwrap_or_default();
        let name = if name.trim().is_empty() { "Tasks".to_string() } else { name.trim().to_string() };
        let components: Vec<String> =
            if item.components.is_empty() { vec!["VTODO".to_string()] } else { item.components.iter().take(16).cloned().collect() };
        // If a mixed calendar became VTODO-only, drop its server Calendar and events.
        if s.mailbox.calendars.iter().any(|c| c.origin.account == account && c.origin.id == item.href)
            && drop_calendar_events(s, account, &item.href, &pending, took)
        {
            if let Some(read_in) = s.dav_seen.get_mut(&account) {
                read_in.retain(|_, r| r.collection != item.href);
            }
            took.calendars += 1;
            dropped_calendar = true;
            changed = true;
        }
        let Ok(a) = s.mailbox.account_mut(account) else { return changed };
        let Some(d) = a.dav.as_mut() else { return changed };
        let room = d.collections.len() < DavServer::MAX_COLLECTIONS;
        match d.collections.iter_mut().find(|c| !c.contacts && c.href == item.href) {
            Some(c) => {
                if (&c.name, c.color, c.read_only, &c.components) != (&name, item.color, item.read_only, &components) {
                    (c.name, c.color, c.read_only, c.components) = (name, item.color, item.read_only, components);
                    changed = true;
                }
            }
            None if room => {
                d.collections.push(DavCollectionState {
                    href: item.href.clone(),
                    name,
                    color: item.color,
                    read_only: item.read_only,
                    components,
                    ..Default::default()
                });
                changed = true;
            }
            None => took.skipped += 1,
        }
    }
    if whole || dropped_calendar {
        sweep(s, account, file);
    }
    changed
}

fn drop_calendar_events(s: &mut Session, account: Id, href: &str, pending: &HashSet<Id>, took: &mut Took) -> bool {
    let ids: HashSet<Id> = s.mailbox.calendars.iter().filter(|c| c.origin.account == account && c.origin.id == href).map(|c| c.id).collect();
    if ids.is_empty() {
        return true;
    }
    let events: Vec<Id> = s
        .mailbox
        .events
        .values()
        .filter(|e| ids.contains(&e.calendar) && e.origin.account == account && !e.origin.id.is_empty())
        .map(|e| e.id)
        .collect();
    if events.iter().any(|e| pending.contains(e)) {
        return false;
    }
    for event in events {
        let _ = s.mailbox.remove_event(event);
        took.removed += 1;
    }
    let in_use: HashSet<Id> = s.mailbox.events.values().map(|e| e.calendar).filter(|c| ids.contains(c)).collect();
    for c in s.mailbox.calendars.iter_mut().filter(|c| in_use.contains(&c.id)) {
        c.origin = Origin::default();
        c.rights = Rights::default();
    }
    s.mailbox.calendars.retain(|c| !ids.contains(&c.id) || in_use.contains(&c.id));
    true
}

/// What the account's events from its server take up here: how many, and their text in bytes
/// ([`text_size`]). Both are capped ([`MAX_ACCOUNT_RESOURCES`], [`MAX_ACCOUNT_TEXT`]).
#[derive(Default)]
struct Room {
    total: usize,
    text: usize,
}

impl Room {
    /// An event of `size` went.
    fn gone(&mut self, size: usize) {
        self.total = self.total.saturating_sub(1);
        self.text = self.text.saturating_sub(size);
    }
}

/// The collection a read is of, and where its events go.
struct Target<'a> {
    account: Id,
    calendar: Id,
    collection: &'a str,
    now: i64,
    /// The events with something that waits to be sent: never changed or removed by a read.
    pending: &'a HashSet<Id>,
}

/// What taking in one read came to.
struct ReadIn {
    /// Something here changed.
    changed: bool,
    /// Every change was taken in, or can never be (an address off the collection, a document
    /// that is too large or no calendar): the read's token may be kept. Not when a change found
    /// no room here.
    all: bool,
}

/// Takes in what one collection's read brought.
///
/// A resource is removed here only on the server's word: a change that says it is gone, or a whole
/// listing of the collection ([`DavRead::members`]) that doesn't name it. Never for anything else.
#[allow(clippy::too_many_arguments)]
fn take_read(
    s: &mut Session,
    to: Target<'_>,
    read: &DavRead,
    offset_at: &dyn Fn(i64) -> i32,
    docs: &mut Docs<'_>,
    room: &mut Room,
    partly_hrefs: &mut HashSet<String>,
    took: &mut Took,
) -> ReadIn {
    let Target { account, calendar, collection, now, pending } = to;
    let owner = s.mailbox.account(account).map(|a| a.email.trim().to_string()).unwrap_or_default();
    // What is here of this collection, by key, and the keys of each resource (so that a change
    // looks at its own resource's and not at all).
    let mut here: HashMap<String, Id> = HashMap::new();
    let mut of_resource: HashMap<String, Vec<String>> = HashMap::new();
    // (Only what the server gave: an event without an address is the mailbox's own, and no
    // listing of the server's can say it is gone.)
    for event in s.mailbox.events.values().filter(|e| e.calendar == calendar && e.origin.account == account && !e.origin.id.is_empty()) {
        here.insert(event.origin.id.clone(), event.id);
        of_resource.entry(resource_of(&event.origin.id).to_string()).or_default().push(event.origin.id.clone());
    }
    let before = (took.added, took.updated, took.removed);
    let mut all = read.changes.len() <= MAX_CHANGES;
    let mut named: HashSet<&str> = HashSet::new();
    for change in read.changes.iter().take(MAX_CHANGES) {
        if !within(collection, &change.href) {
            took.skipped += 1;
            continue;
        }
        named.insert(change.href.as_str());
        // What it brings, and whether that is all of it (when not, nothing of it is removed).
        let mut fresh: Vec<(String, Event)> = Vec::new();
        let mut whole = true;
        if !change.gone {
            let raw = change.raw.as_deref().filter(|r| r.len() <= MAX_READ && change.etag.len() <= MAX_KEY);
            let Some(raw) = raw.filter(|r| whole_calendar(r)) else {
                // (Not a calendar this can read: what is here of it stays, and it is not
                // fetched again until it changes.)
                took.skipped += 1;
                remember(s, account, collection, change, now, true);
                continue;
            };
            let events = mailcraft_ical::parse(raw, offset_at).events;
            let parsed = events.len();
            fresh = keyed(&change.href, events);
            // (Each event the document holds came out of it: a part the reader couldn't make out is
            // no word that what was here of it went.)
            let written = raw.lines().filter(|l| l.trim().eq_ignore_ascii_case("BEGIN:VEVENT")).count();
            whole = parsed <= MAX_PER_RESOURCE && fresh.len() == parsed && parsed >= written;
        }
        let old: Vec<(String, Id)> =
            of_resource.get(change.href.as_str()).into_iter().flatten().filter_map(|k| here.get(k).map(|i| (k.clone(), *i))).collect();
        let new_keys: HashSet<String> = fresh.iter().map(|(k, _)| k.clone()).collect();
        for (key, id) in old.iter().filter(|(k, _)| (change.gone || whole) && !new_keys.contains(k)) {
            let size = s.mailbox.event(*id).map_or(0, text_size);
            if !pending.contains(id) && s.mailbox.remove_event(*id).is_ok() {
                here.remove(key);
                if let Some(keys) = of_resource.get_mut(change.href.as_str()) {
                    keys.retain(|k| k != key);
                }
                room.gone(size);
                took.removed += 1;
            }
        }
        // (When its events end, for the documents' room: a series is as late as can be.)
        let end = fresh.iter().map(|(_, e)| if e.recurrence.is_some() { i64::MAX } else { e.instants(offset_at).1 }).max().unwrap_or(i64::MIN);
        let gives = !fresh.is_empty();
        let mut partly = false;
        for (key, mut event) in fresh {
            event.calendar = calendar;
            event.origin = Origin {
                account,
                id: key.clone(),
                change_key: change.etag.clone(),
                series: if key == change.href { String::new() } else { change.href.clone() },
                guest: !owner.is_empty()
                    && event.organizer.as_ref().is_some_and(|o| !o.email.trim().is_empty() && !o.email.trim().eq_ignore_ascii_case(&owner)),
                occurrence: None,
                // (When its series has a changed day, as the reader made it out: an invitation to
                // that day names it by it.)
                original: event.origin.original,
            };
            tidy(&mut event);
            let size = text_size(&event);
            match here.get(&key).copied() {
                Some(id) if pending.contains(&id) => {}
                Some(id) => {
                    event.id = id;
                    let old = s.mailbox.event(id).map_or(0, text_size);
                    if s.mailbox.event(id) == Some(&event) {
                        // (As it was.)
                    } else if room.text.saturating_sub(old).saturating_add(size) > MAX_ACCOUNT_TEXT {
                        // (No room for the new version: the one here stays as it is, and the new
                        // one is asked for again.)
                        took.skipped += 1;
                        took.full = true;
                        all = false;
                        partly = true;
                    } else if let Ok(slot) = s.mailbox.event_mut(id) {
                        *slot = event;
                        room.text = room.text.saturating_sub(old).saturating_add(size);
                        took.updated += 1;
                    }
                }
                None if room.total < MAX_ACCOUNT_RESOURCES && room.text.saturating_add(size) <= MAX_ACCOUNT_TEXT => {
                    if let Ok(id) = s.mailbox.add_event(event) {
                        of_resource.entry(change.href.clone()).or_default().push(key.clone());
                        here.insert(key, id);
                        room.total = room.total.saturating_add(1);
                        room.text = room.text.saturating_add(size);
                        took.added += 1;
                    }
                }
                None => {
                    // (No room: asked for again, so the token stays; and said.)
                    took.skipped += 1;
                    took.full = true;
                    all = false;
                    partly = true;
                }
            }
        }
        if change.gone {
            forget_seen(s, account, &change.href);
        } else if partly {
            partly_hrefs.insert(change.href.clone());
            // Not all of it is here: it isn't named as here under its ETag, so that it is fetched
            // again (and nothing of it remembered as read).
            for key in of_resource.get(change.href.as_str()).into_iter().flatten() {
                if let Some(id) = here.get(key)
                    && let Ok(event) = s.mailbox.event_mut(*id)
                {
                    event.origin.change_key.clear();
                }
            }
            forget_seen(s, account, &change.href);
        } else {
            remember(s, account, collection, change, now, !gives);
        }
        if let Some(store) = docs.store() {
            store.drop_one(&change.href);
            // (Kept for an event to be edited by: a document that gave none is not kept.)
            if let Some(doc) = change.raw.as_deref().filter(|_| !change.gone && gives) {
                // (What is asked of the events when there is no room is how they are now, once.)
                store.keep(&change.href, doc, end, &|| ends_of(s, account, offset_at));
            }
        }
    }
    // What a whole listing of the collection doesn't name is gone: a resource goes whole, its
    // series, its changed occurrences and all, unless something here waits to be sent for it.
    if let Some(members) = read.members.as_ref().filter(|m| m.len() <= MAX_RESOURCES) {
        let present: HashSet<&str> = members.iter().map(String::as_str).chain(named.iter().copied()).collect();
        // (What is held of the collection now: a listing that takes all of it is believed, but its
        // token and change tag are not kept, so that the next run looks again.)
        let held: usize = of_resource.values().map(Vec::len).sum();
        let mut swept = 0usize;
        let gone: Vec<String> = of_resource
            .iter()
            .filter(|(resource, keys)| {
                !present.contains(resource.as_str()) && !keys.is_empty() && keys.iter().all(|k| here.get(k).is_some_and(|id| !pending.contains(id)))
            })
            .map(|(resource, _)| resource.clone())
            .collect();
        for resource in gone {
            for key in of_resource.get(&resource).into_iter().flatten() {
                let Some(id) = here.get(key) else { continue };
                let size = s.mailbox.event(*id).map_or(0, text_size);
                if s.mailbox.remove_event(*id).is_ok() {
                    room.gone(size);
                    took.removed += 1;
                    swept += 1;
                }
            }
            if let Some(store) = docs.store() {
                store.drop_one(&resource);
            }
        }
        if held > 0 && swept == held {
            all = false;
        }
        if let Some(read_in) = s.dav_seen.get_mut(&account) {
            read_in.retain(|href, r| r.collection != collection || present.contains(href.as_str()));
        }
    }
    ReadIn { changed: (took.added, took.updated, took.removed) != before, all }
}

fn record_backfill(s: &mut Session, account: Id, collection: &str, href: &str, etag: &str) {
    if etag.len() > MAX_KEY {
        return;
    }
    let map = s.dav_task_backfill.entry(account).or_default().entry(collection.to_string()).or_default();
    if map.len() < MAX_SEEN || map.contains_key(href) {
        map.insert(href.to_string(), etag.to_string());
    }
}

/// Takes in what one CalDAV collection's read brought for `VTODO` tasks (read-only).
#[allow(clippy::too_many_arguments)]
fn take_tasks_read(
    s: &mut Session,
    account: Id,
    collection: &str,
    now: i64,
    has_calendar: bool,
    needs_task_init: bool,
    read: &DavRead,
    offset_at: &dyn Fn(i64) -> i32,
    docs: &mut Docs<'_>,
    room: &mut Room,
    dav_tasks: &mut usize,
    partly_hrefs: &mut HashSet<String>,
    took: &mut Took,
) -> ReadIn {
    let mut here: HashMap<String, Id> = HashMap::new();
    let mut of_resource: HashMap<String, Vec<String>> = HashMap::new();
    for task in s.mailbox.tasks.values().filter(|t| t.origin.account == account && t.list == collection && !t.origin.id.is_empty()) {
        here.insert(task.origin.id.clone(), task.id);
        of_resource.entry(resource_of(&task.origin.id).to_string()).or_default().push(task.origin.id.clone());
    }
    let before = (took.added, took.updated, took.removed);
    let mut queue_changed = false;
    let mut all = read.changes.len() <= MAX_CHANGES;
    let mut named: HashSet<&str> = HashSet::new();
    for change in read.changes.iter().take(MAX_CHANGES) {
        if !within(collection, &change.href) {
            if !has_calendar {
                took.skipped += 1;
            }
            continue;
        }
        named.insert(change.href.as_str());
        let mut fresh: Vec<(String, Task)> = Vec::new();
        let mut whole = true;
        if !change.gone {
            let raw = change.raw.as_deref().filter(|r| r.len() <= MAX_READ && change.etag.len() <= MAX_KEY);
            let Some(raw) = raw.filter(|r| whole_calendar(r)) else {
                if needs_task_init {
                    record_backfill(s, account, collection, &change.href, &change.etag);
                }
                if !has_calendar {
                    took.skipped += 1;
                    remember(s, account, collection, change, now, true);
                    if let Some(store) = docs.store() {
                        store.drop_one(&change.href);
                    }
                } else if !s.mailbox.events.values().any(|e| e.origin.account == account && resource_of(&e.origin.id) == change.href)
                    && let Some(store) = docs.store()
                {
                    store.drop_one(&change.href);
                }
                continue;
            };
            let mut tasks = mailcraft_ical::parse(raw, offset_at).tasks;
            for task in &mut tasks {
                tidy_task(task);
            }
            let parsed = tasks.len();
            fresh = keyed_tasks(&change.href, tasks);
            let written = raw.lines().filter(|l| l.trim().eq_ignore_ascii_case("BEGIN:VTODO")).count();
            whole = parsed <= MAX_PER_RESOURCE && fresh.len() == parsed && parsed >= written;
        }
        let old: Vec<(String, Id)> =
            of_resource.get(change.href.as_str()).into_iter().flatten().filter_map(|k| here.get(k).map(|i| (k.clone(), *i))).collect();
        let new_keys: HashSet<String> = fresh.iter().map(|(k, _)| k.clone()).collect();
        for (key, id) in old.iter().filter(|(k, _)| (change.gone || whole) && !new_keys.contains(k)) {
            let old_size = s.mailbox.task(*id).map_or(0, task_text_size);
            if s.mailbox.remove_task_quietly(*id).is_ok() {
                room.gone(old_size);
                *dav_tasks = dav_tasks.saturating_sub(1);
                here.remove(key);
                if let Some(keys) = of_resource.get_mut(change.href.as_str()) {
                    keys.retain(|k| k != key);
                }
                took.removed += 1;
            }
        }
        if change.gone {
            let had = s.mailbox.task_gone.len();
            s.mailbox.task_gone.retain(|g| !(g.account == account && g.list == collection && resource_of(&g.id) == resource_of(&change.href)));
            queue_changed |= s.mailbox.task_gone.len() != had;
            if let Some(backfill) = s.dav_task_backfill.get_mut(&account).and_then(|b| b.get_mut(collection)) {
                backfill.remove(&change.href);
            }
            if !has_calendar {
                forget_seen(s, account, &change.href);
            }
            if (!has_calendar || !s.mailbox.events.values().any(|e| e.origin.account == account && resource_of(&e.origin.id) == change.href))
                && let Some(store) = docs.store()
            {
                store.drop_one(&change.href);
            }
            continue;
        }
        if whole {
            let fresh_uids: HashSet<&str> = fresh.iter().map(|(_, t)| t.uid.as_str()).collect();
            let had = s.mailbox.task_gone.len();
            s.mailbox.task_gone.retain(|g| {
                !(g.account == account
                    && g.list == collection
                    && resource_of(&g.id) == resource_of(&change.href)
                    && !g.uid.is_empty()
                    && !fresh_uids.contains(g.uid.as_str()))
            });
            queue_changed |= s.mailbox.task_gone.len() != had;
        }
        if fresh.is_empty() {
            if needs_task_init {
                record_backfill(s, account, collection, &change.href, &change.etag);
            }
            if !has_calendar {
                remember(s, account, collection, change, now, true);
            }
            if (!has_calendar || !s.mailbox.events.values().any(|e| e.origin.account == account && resource_of(&e.origin.id) == change.href))
                && let Some(store) = docs.store()
            {
                store.drop_one(&change.href);
            }
            continue;
        }
        let mut partly = false;
        let mut kept = 0usize;
        for (key, mut task) in fresh {
            if s.mailbox.task_gone.iter().any(|g| {
                g.account == account
                    && g.list == collection
                    && resource_of(&g.id) == resource_of(&change.href)
                    && if g.uid.is_empty() { g.id == key } else { g.uid == task.uid }
            }) {
                continue;
            }
            kept += 1;
            task.origin = Origin { account, id: key.clone(), change_key: change.etag.clone(), ..Default::default() };
            task.list = collection.to_string();
            task.synced = None;
            let size = task_text_size(&task);
            let existing = here.get(&key).copied();
            let replace_new_uid =
                existing.is_some_and(|id| s.mailbox.task(id).is_some_and(|old| !old.uid.is_empty() && !task.uid.is_empty() && old.uid != task.uid));
            let mut shrank_or_same = false;
            if replace_new_uid && let Some(id) = existing {
                let old_size = s.mailbox.task(id).map_or(0, task_text_size);
                let fits = *dav_tasks <= MAX_DAV_TASKS
                    && room.total <= MAX_ACCOUNT_RESOURCES
                    && (size <= old_size || room.text.saturating_sub(old_size).saturating_add(size) <= MAX_ACCOUNT_TEXT);
                if !fits {
                    took.skipped += 1;
                    took.full = true;
                    all = false;
                    partly = true;
                    continue;
                }
                shrank_or_same = size <= old_size;
                if s.mailbox.remove_task_quietly(id).is_ok() {
                    room.gone(old_size);
                    *dav_tasks = dav_tasks.saturating_sub(1);
                    here.remove(&key);
                    if let Some(keys) = of_resource.get_mut(change.href.as_str()) {
                        keys.retain(|k| k != &key);
                    }
                    took.removed += 1;
                }
            }
            match here.get(&key).copied() {
                Some(id) => {
                    if let Some(old) = s.mailbox.task(id).cloned() {
                        task.id = old.id;
                        task.message = old.message;
                        task.imported.clone_from(&old.imported);
                        task.local_only = old.local_only;
                        task.kept_here = old.kept_here;
                        let old_size = task_text_size(&old);
                        if old == task {
                        } else if size > old_size && room.text.saturating_sub(old_size).saturating_add(size) > MAX_ACCOUNT_TEXT {
                            took.skipped += 1;
                            took.full = true;
                            all = false;
                            partly = true;
                        } else if let Ok(slot) = s.mailbox.task_mut(id) {
                            *slot = task;
                            room.text = room.text.saturating_sub(old_size).saturating_add(size);
                            took.updated += 1;
                        }
                    }
                }
                None if *dav_tasks < MAX_DAV_TASKS
                    && room.total < MAX_ACCOUNT_RESOURCES
                    && (shrank_or_same || room.text.saturating_add(size) <= MAX_ACCOUNT_TEXT) =>
                {
                    let id = s.mailbox.add_task(task);
                    of_resource.entry(change.href.clone()).or_default().push(key.clone());
                    here.insert(key, id);
                    *dav_tasks = dav_tasks.saturating_add(1);
                    room.total = room.total.saturating_add(1);
                    room.text = room.text.saturating_add(size);
                    took.added += 1;
                }
                None => {
                    took.skipped += 1;
                    took.full = true;
                    all = false;
                    partly = true;
                }
            }
        }
        if partly {
            partly_hrefs.insert(change.href.clone());
            for key in of_resource.get(change.href.as_str()).into_iter().flatten() {
                if let Some(id) = here.get(key)
                    && let Ok(task) = s.mailbox.task_mut(*id)
                {
                    task.origin.change_key.clear();
                }
            }
            forget_seen(s, account, &change.href);
            if let Some(backfill) = s.dav_task_backfill.get_mut(&account).and_then(|b| b.get_mut(collection)) {
                backfill.remove(&change.href);
            }
        } else if kept == 0 {
            if !has_calendar {
                remember(s, account, collection, change, now, true);
            }
            if needs_task_init {
                record_backfill(s, account, collection, &change.href, &change.etag);
            }
            if (!has_calendar || !s.mailbox.events.values().any(|e| e.origin.account == account && resource_of(&e.origin.id) == change.href))
                && let Some(store) = docs.store()
            {
                store.drop_one(&change.href);
            }
            continue;
        } else {
            remember(s, account, collection, change, now, false);
            if needs_task_init {
                record_backfill(s, account, collection, &change.href, &change.etag);
            }
        }
        if (!has_calendar || !s.mailbox.events.values().any(|e| e.origin.account == account && resource_of(&e.origin.id) == change.href))
            && let Some(store) = docs.store()
        {
            store.drop_one(&change.href);
            if let Some(doc) = change.raw.as_deref() {
                store.keep(&change.href, doc, i64::MIN, &|| ends_of(s, account, offset_at));
            }
        }
    }
    if read.members.as_ref().is_some_and(|m| m.len() > MAX_RESOURCES) {
        all = false;
    }
    if let Some(members) = read.members.as_ref().filter(|m| m.len() <= MAX_RESOURCES) {
        let present: HashSet<&str> = members.iter().map(String::as_str).chain(named.iter().copied()).collect();
        let held: usize = of_resource.values().map(Vec::len).sum();
        let mut swept = 0usize;
        let gone: Vec<String> = of_resource
            .iter()
            .filter(|(resource, keys)| !present.contains(resource.as_str()) && !keys.is_empty())
            .map(|(resource, _)| resource.clone())
            .collect();
        for resource in gone {
            for key in of_resource.get(&resource).into_iter().flatten() {
                let Some(id) = here.get(key) else { continue };
                let old_size = s.mailbox.task(*id).map_or(0, task_text_size);
                if s.mailbox.remove_task_quietly(*id).is_ok() {
                    room.gone(old_size);
                    *dav_tasks = dav_tasks.saturating_sub(1);
                    took.removed += 1;
                    swept += 1;
                }
            }
            if (!has_calendar || !s.mailbox.events.values().any(|e| e.origin.account == account && resource_of(&e.origin.id) == resource))
                && let Some(store) = docs.store()
            {
                store.drop_one(&resource);
            }
        }
        if held > 0 && swept == held {
            all = false;
        }
        if !has_calendar && let Some(read_in) = s.dav_seen.get_mut(&account) {
            read_in.retain(|href, r| r.collection != collection || present.contains(href.as_str()));
        }
        if let Some(backfill) = s.dav_task_backfill.get_mut(&account).and_then(|b| b.get_mut(collection)) {
            backfill.retain(|href, _| present.contains(href.as_str()));
        }
        let had = s.mailbox.task_gone.len();
        s.mailbox.task_gone.retain(|g| !(g.account == account && g.list == collection && !present.contains(resource_of(&g.id))));
        queue_changed |= s.mailbox.task_gone.len() != had;
    }
    ReadIn { changed: queue_changed || (took.added, took.updated, took.removed) != before, all }
}

/// Remembers a resource read in that no event here can be told by: one without an ETag (so that
/// it is read again after a day) or one that gave no event (so that it is not fetched again until
/// it changes). Anything else is forgotten.
fn remember(s: &mut Session, account: Id, collection: &str, change: &DavChange, now: i64, bare: bool) {
    if !bare && !change.etag.is_empty() {
        forget_seen(s, account, &change.href);
        return;
    }
    let read_in = s.dav_seen.entry(account).or_default();
    if read_in.len() < MAX_SEEN || read_in.contains_key(&change.href) {
        // (An ETag past the cap is none: the resource is then read again after a day.)
        let etag = if change.etag.len() <= MAX_KEY { change.etag.clone() } else { String::new() };
        let seen = Seen { collection: collection.to_string(), etag, at: now, bare };
        read_in.insert(change.href.clone(), seen);
    }
}

fn forget_seen(s: &mut Session, account: Id, href: &str) {
    if let Some(read_in) = s.dav_seen.get_mut(&account) {
        read_in.remove(href);
    }
}

/// The end of each of the account's events that has a kept document, by the document's name, as
/// the events are now (a series that never ends is as late as can be).
fn ends_of(s: &Session, account: Id, offset_at: &dyn Fn(i64) -> i32) -> HashMap<String, i64> {
    let mut ends: HashMap<String, i64> = HashMap::new();
    for e in s.mailbox.events.values().filter(|e| e.origin.account == account && !e.origin.id.is_empty()) {
        let end = if e.recurrence.is_some() { i64::MAX } else { e.instants(offset_at).1 };
        let slot = ends.entry(raw::name_of(resource_of(&e.origin.id))).or_insert(i64::MIN);
        *slot = (*slot).max(end);
    }
    for t in s.mailbox.tasks.values().filter(|t| t.origin.account == account && !t.origin.id.is_empty()) {
        ends.entry(raw::name_of(resource_of(&t.origin.id))).or_insert(i64::MIN);
    }
    ends
}

/// Lets go of the documents no event or task names any more.
fn sweep(s: &Session, account: Id, file: Option<&std::path::Path>) {
    let Some(file) = file else { return };
    let named: HashSet<String> = s
        .mailbox
        .events
        .values()
        .filter(|e| e.origin.account == account && !e.origin.id.is_empty())
        .map(|e| resource_of(&e.origin.id).to_string())
        .chain(
            s.mailbox
                .tasks
                .values()
                .filter(|t| t.origin.account == account && !t.origin.id.is_empty())
                .map(|t| resource_of(&t.origin.id).to_string()),
        )
        .collect();
    raw::sweep(file, account, &named);
}

fn task_text_size(t: &Task) -> usize {
    let categories = t.categories.iter().fold(0usize, |n, c| n.saturating_add(c.len()));
    let synced = t.synced.as_ref().map_or(0, |s| {
        s.title.len().saturating_add(s.notes.len()).saturating_add(s.categories.iter().fold(0usize, |n, c| n.saturating_add(c.len())))
    });
    [t.title.len(), t.notes.len(), t.uid.len(), t.list.len(), t.origin.id.len(), t.origin.change_key.len(), categories, synced]
        .into_iter()
        .fold(0usize, usize::saturating_add)
}

fn truncate_bytes(s: &str, max_bytes: usize) -> &str {
    let mut end = 0;
    for (idx, ch) in s.char_indices() {
        if idx + ch.len_utf8() > max_bytes {
            break;
        }
        end = idx + ch.len_utf8();
    }
    &s[..end]
}

pub(super) fn keyed_tasks(href: &str, tasks: Vec<Task>) -> Vec<(String, Task)> {
    let uids: HashSet<String> = tasks.iter().map(|t| t.uid.clone()).collect();
    let (mut main, mut others): (Vec<Task>, Vec<Task>) = tasks.into_iter().take(MAX_PER_RESOURCE).partition(|t| {
        !t.uid.rsplit_once('#').is_some_and(|(base, suffix)| {
            uids.contains(base) || (base.len() + 1 + suffix.len() >= MAX_KEY.saturating_sub(3) && uids.iter().any(|u| u.starts_with(base)))
        })
    });
    main.append(&mut others);
    let mut out: Vec<(String, Task)> = Vec::new();
    let mut keys: HashSet<String> = HashSet::new();
    for (n, task) in main.into_iter().enumerate() {
        let key = if n == 0 { href.to_string() } else { format!("{href}#{}", if task.uid.is_empty() { n.to_string() } else { task.uid.clone() }) };
        if key.len() <= MAX_KEY && keys.insert(key.clone()) {
            out.push((key, task));
        }
    }
    out
}

pub(super) fn tidy_task(task: &mut Task) {
    let line = |text: &str| mailcraft_names::incoming(text, MAX_LINE).unwrap_or_default();
    let plain =
        |text: &str, max: usize| -> String { text.chars().filter(|c| !c.is_control() && !mailcraft_names::is_format(*c)).take(max).collect() };
    task.title = line(&task.title);
    task.notes =
        task.notes.chars().filter(|c| matches!(c, '\n' | '\t') || !(c.is_control() || mailcraft_names::is_format(*c))).take(MAX_NOTE).collect();
    let tidy_uid = plain(&task.uid, usize::MAX);
    task.uid = if tidy_uid.len() <= MAX_KEY {
        tidy_uid
    } else if let Some((base, suffix)) = tidy_uid.rsplit_once('#') {
        if suffix.len() + 1 < MAX_KEY {
            let keep_base = MAX_KEY - suffix.len() - 1;
            format!("{}#{suffix}", truncate_bytes(base, keep_base))
        } else {
            truncate_bytes(&tidy_uid, MAX_KEY).to_string()
        }
    } else {
        truncate_bytes(&tidy_uid, MAX_KEY).to_string()
    };
    task.categories.truncate(MAX_CATEGORIES);
    task.categories = task.categories.iter().filter_map(|c| mailcraft_names::incoming(c, MAX_LINE)).collect();
}

/// The events of one resource under the keys they are kept by: the first that is not a changed
/// occurrence under the resource's address (the series, or the event), the others under it and
/// `#` and their own uid. At most [`MAX_PER_RESOURCE`], none twice, none whose key is too long.
fn keyed(href: &str, events: Vec<Event>) -> Vec<(String, Event)> {
    let uids: HashSet<String> = events.iter().map(|e| e.uid.clone()).collect();
    let (mut main, mut others): (Vec<Event>, Vec<Event>) =
        events.into_iter().take(MAX_PER_RESOURCE).partition(|e| !e.uid.split_once('#').is_some_and(|(base, _)| uids.contains(base)));
    main.append(&mut others);
    let mut out: Vec<(String, Event)> = Vec::new();
    let mut keys: HashSet<String> = HashSet::new();
    for (n, event) in main.into_iter().enumerate() {
        let key = if n == 0 { href.to_string() } else { format!("{href}#{}", if event.uid.is_empty() { n.to_string() } else { event.uid.clone() }) };
        if key.len() <= MAX_KEY && keys.insert(key.clone()) {
            out.push((key, event));
        }
    }
    out
}

/// A server's event cut to what the mailbox keeps: no control or format character (a
/// right-to-left override makes a title read as something else), every text capped, as for a
/// subscribed calendar.
fn tidy(event: &mut Event) {
    let line = |text: &str| mailcraft_names::incoming(text, MAX_LINE).unwrap_or_default();
    let plain =
        |text: &str, max: usize| -> String { text.chars().filter(|c| !c.is_control() && !mailcraft_names::is_format(*c)).take(max).collect() };
    event.title = line(&event.title);
    event.location = line(&event.location);
    event.description = event
        .description
        .chars()
        .filter(|c| matches!(c, '\n' | '\t') || !(c.is_control() || mailcraft_names::is_format(*c)))
        .take(MAX_NOTE)
        .collect();
    event.uid = plain(&event.uid, MAX_KEY);
    event.start_zone = plain(&event.start_zone, MAX_LINE);
    event.end_zone = plain(&event.end_zone, MAX_LINE);
    event.categories.truncate(MAX_CATEGORIES);
    event.categories = event.categories.iter().filter_map(|c| mailcraft_names::incoming(c, MAX_LINE)).collect();
    event.attendees.truncate(MAX_ATTENDEES);
    for person in event.organizer.iter_mut().chain(event.attendees.iter_mut().map(|a| &mut a.address)) {
        person.name = line(&person.name);
        person.email = plain(&person.email, MAX_LINE);
    }
    if let Some(online) = event.online.as_mut() {
        online.join_url = plain(&online.join_url, MAX_KEY);
    }
    event.exceptions.truncate(MAX_EXCEPTIONS);
}

/// The bytes of text an event of the server's takes up here, counted against [`MAX_ACCOUNT_TEXT`]
/// (each skipped day as the size of a date).
pub(crate) fn text_size(e: &Event) -> usize {
    let people = e
        .organizer
        .iter()
        .chain(e.attendees.iter().map(|a| &a.address))
        .fold(0usize, |n, p| n.saturating_add(p.name.len()).saturating_add(p.email.len()));
    let categories = e.categories.iter().fold(0usize, |n, c| n.saturating_add(c.len()));
    [
        e.title.len(),
        e.location.len(),
        e.description.len(),
        e.uid.len(),
        e.start_zone.len(),
        e.end_zone.len(),
        e.origin.id.len(),
        e.origin.change_key.len(),
        e.origin.series.len(),
        e.online.as_ref().map_or(0, |o| o.join_url.len()),
        e.exceptions.len().saturating_mul(std::mem::size_of::<mailcraft_time::Date>()),
        people,
        categories,
    ]
    .iter()
    .fold(0usize, |n, part| n.saturating_add(*part))
}

/// The kept documents, where there is a place to keep them.
#[cfg(not(target_arch = "wasm32"))]
mod raw {
    pub(super) use crate::dav_raw::{Store, name_of, sweep};
}

/// Without a folder to keep them in (the browser): none is kept.
#[cfg(target_arch = "wasm32")]
mod raw {
    use std::collections::{HashMap, HashSet};
    use std::path::Path;
    pub(super) fn name_of(href: &str) -> String {
        href.to_string()
    }
    pub(super) struct Store;
    impl Store {
        pub(super) fn open(_: &Path, _: u64) -> Store {
            Store
        }
        pub(super) fn drop_one(&mut self, _: &str) {}
        pub(super) fn keep(&mut self, _: &str, _: &str, _: i64, _: &dyn Fn() -> HashMap<String, i64>) -> bool {
            false
        }
    }
    pub(super) fn sweep(_: &Path, _: u64, _: &HashSet<String>) {}
}
