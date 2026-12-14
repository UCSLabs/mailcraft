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

use mailcraft_model::contact_sync::{ContactChange, ContactChangeKind, ContactFolder, MAX_CONTACT_FOLDERS};
use mailcraft_model::dav_down::{MAX_ACCOUNT_RESOURCES, MAX_ACCOUNT_TEXT, MAX_CHANGES, MAX_KNOWN, MAX_READ, MAX_RESOURCES};
use mailcraft_model::remote::{EventChange, EventChangeKind, MAX_CONTACTS, MAX_KEY};
use mailcraft_model::{
    Calendar, Contact, DavAsk, DavAskCollection, DavChange, DavCollectionState, DavDownload, DavKnown, DavListing, DavProblem, DavRead, DavReadState,
    DavServer, DavUpload, DavUploadKind, DavUploadOp, DavUploaded, Event, Id, Mailbox, Origin, Rights, Task, TaskFields, TaskGone, origin_of,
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

/// Snapshot of a local item as last handed to the host by `sync.davChanges`.
#[derive(Clone, Debug, PartialEq)]
pub struct DavSent {
    pub kind: DavUploadKind,
    pub item: DavSentItem,
}

/// Snapshot payload of a [`DavSent`] entry.
#[derive(Clone, Debug, PartialEq)]
pub enum DavSentItem {
    Event(Box<Event>),
    Contact(Box<Contact>),
    Task(TaskFields),
}

const EVENT_UID_SALT: u64 = 0x4556_454E_5400_0001;
const CONTACT_UID_SALT: u64 = 0x434F_4E54_4143_5402;
const TASK_UID_SALT: u64 = 0x5441_534B_0000_0003;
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
            .params(r#"{"account"?: number} — answers what was changed here that a host should send to an account's calendar and contacts server: {"upload": DavUpload | null}."#)
            .when(available),
        CommandSpec::new("sync.applyDavUploaded", "Apply Uploaded Calendar and Contacts Changes", "Send / Receive", uploaded)
            .pure()
            .params(r#"{"result": DavUploaded} — takes in what a calendar and contacts server made of changes sent to it."#)
            .when(super::dav_account::switched_on),
    ]
}

/// Why the commands are out of reach, when they are: the feature is switched off, or no account
/// has a calendar and contacts server.
fn available(s: &Session) -> Option<&'static str> {
    super::dav_account::switched_on(s).or_else(|| {
        if s.mailbox
            .accounts
            .iter()
            .any(|a| a.may_have_dav() && (a.contacts_in_dav() || a.dav.as_ref().is_some_and(|d| !d.calendar_homes.is_empty())))
        {
            None
        } else {
            Some("no account has a calendar and contacts server")
        }
    })
}

fn slash(collection: &str) -> String {
    if collection.ends_with('/') { collection.to_string() } else { format!("{collection}/") }
}

fn supports_vevent(components: &[String]) -> bool {
    components.is_empty() || components.iter().any(|c| c == "VEVENT")
}

fn supports_vtodo(components: &[String]) -> bool {
    components.is_empty() || components.iter().any(|c| c == "VTODO")
}

static UID_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn create_uid(uids: &mut HashMap<(Id, u8, Id), String>, key: (Id, u8, Id), salt: u64, rev: u64, now: i64) -> String {
    if let Some(existing) = uids.get(&key) {
        return existing.clone();
    }
    let seq = UID_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut a = key.2.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ salt ^ seq.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    a ^= a >> 30;
    a = a.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    a ^= a >> 27;
    let mut b = a.wrapping_mul(0x94D0_49BB_1331_11EB) ^ rev ^ (now as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    b ^= b >> 31;
    let uid = format!("{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}", a >> 32, (a >> 16) & 0xFFFF, a & 0xFFF, (b >> 48) & 0xFFF, b & 0xFFFF_FFFF_FFFF);
    uids.insert(key, uid.clone());
    uid
}

fn changes(s: &mut Session, v: &Value) -> CmdResult {
    if !s.dav_writes_on() {
        return Err(fail(NOT_YET));
    }
    let now = s.now();
    let rev = s.rev();
    let wanted = v.get("account").and_then(Value::as_u64);
    let account = s
        .mailbox
        .accounts
        .iter()
        .find(|a| {
            a.may_have_dav()
                && (a.contacts_in_dav() || a.dav.as_ref().is_some_and(|d| !d.calendar_homes.is_empty()))
                && wanted.is_none_or(|id| id == a.id)
        })
        .ok_or_else(|| fail("no account has a calendar and contacts server"))?;
    let Some(server) = account.dav.as_ref() else { return Err(fail("no account has a calendar and contacts server")) };
    let mut ops: Vec<DavUploadOp> = Vec::new();
    let mut sent_ops: Vec<((Id, u8, Id), DavSent)> = Vec::new();
    let mut in_flight_creates: Vec<((Id, u8, Id), (String, String))> = Vec::new();
    let opts = mailcraft_ical::WriteOptions { now, ..Default::default() };
    let zone = Some(s.zone());

    for change in &s.mailbox.event_changes {
        if change.account != account.id {
            continue;
        }
        let cal_id = match change.kind {
            EventChangeKind::Delete => change.base.as_deref().map(|b| b.calendar).or_else(|| s.mailbox.event(change.event).map(|e| e.calendar)),
            EventChangeKind::Create | EventChangeKind::Update => s.mailbox.event(change.event).map(|e| e.calendar),
            EventChangeKind::Respond | EventChangeKind::Forward => continue,
        };
        let Some(cal) = cal_id.and_then(|id| s.mailbox.calendar(id)) else { continue };
        if cal.origin.account != account.id {
            continue;
        }
        let Some(col) = server.collections.iter().find(|c| !c.contacts && c.href == cal.origin.id && !c.read_only) else {
            continue;
        };
        let collection_href = col.href.clone();
        match change.kind {
            EventChangeKind::Create => {
                let Some(event) = s.mailbox.event(change.event) else { continue };
                let uuid = create_uid(&mut s.dav_create_uids, (account.id, 0, change.event), EVENT_UID_SALT, rev, now);
                let href = format!("{}{uuid}.ics", slash(&collection_href));
                let raw = mailcraft_ical::write_in(&[event], &[], &opts, zone);
                sent_ops.push((
                    (account.id, 0, change.event),
                    DavSent { kind: DavUploadKind::Create, item: DavSentItem::Event(Box::new(event.clone())) },
                ));
                in_flight_creates.push(((account.id, 0, change.event), (collection_href.clone(), href.clone())));
                ops.push(DavUploadOp {
                    id: change.event,
                    kind: DavUploadKind::Create,
                    collection_href,
                    href,
                    etag: String::new(),
                    raw,
                    contacts: false,
                    is_task: false,
                });
            }
            EventChangeKind::Update => {
                let Some(event) = s.mailbox.event(change.event) else { continue };
                let href = resource_of(if event.origin.id.is_empty() { &change.remote } else { &event.origin.id }).to_string();
                if href.is_empty() {
                    continue;
                }
                let etag = event.origin.change_key.clone();
                let raw = mailcraft_ical::write_in(&[event], &[], &opts, zone);
                sent_ops.push((
                    (account.id, 0, change.event),
                    DavSent { kind: DavUploadKind::Update, item: DavSentItem::Event(Box::new(event.clone())) },
                ));
                ops.push(DavUploadOp {
                    id: change.event,
                    kind: DavUploadKind::Update,
                    collection_href,
                    href,
                    etag,
                    raw,
                    contacts: false,
                    is_task: false,
                });
            }
            EventChangeKind::Delete => {
                s.dav_create_uids.remove(&(account.id, 0, change.event));
                let href = resource_of(&change.remote).to_string();
                if href.is_empty() {
                    continue;
                }
                let etag = change.base.as_deref().map(|b| b.origin.change_key.clone()).unwrap_or_default();
                if etag.is_empty() {
                    continue;
                }
                sent_ops.push((
                    (account.id, 0, change.event),
                    DavSent { kind: DavUploadKind::Delete, item: DavSentItem::Event(Box::new(change.base.as_deref().cloned().unwrap_or_default())) },
                ));
                ops.push(DavUploadOp {
                    id: change.event,
                    kind: DavUploadKind::Delete,
                    collection_href,
                    href,
                    etag,
                    raw: String::new(),
                    contacts: false,
                    is_task: false,
                });
            }
            EventChangeKind::Respond | EventChangeKind::Forward => {}
        }
    }

    let held_deletions = super::contacts_move::held_deletions(&s.mailbox);
    for change in s.mailbox.contact_changes.iter().filter(|_| account.may_have_contacts_in_dav()) {
        if change.account != account.id {
            continue;
        }
        let Some(folder) = s.mailbox.contact_folder(change.folder).filter(|f| f.account == account.id && !f.remote.is_empty()) else {
            continue;
        };
        let Some(col) = server.collections.iter().find(|c| c.contacts && c.href == folder.remote && !c.read_only) else {
            continue;
        };
        let collection_href = col.href.clone();
        match change.kind {
            ContactChangeKind::Create => {
                let Some(contact) = s.mailbox.contact(change.contact) else { continue };
                let uuid = create_uid(&mut s.dav_create_uids, (account.id, 1, change.contact), CONTACT_UID_SALT, rev, now);
                let href = format!("{}{uuid}.vcf", slash(&collection_href));
                let raw = mailcraft_vcard::write(&[contact]);
                sent_ops.push((
                    (account.id, 1, change.contact),
                    DavSent { kind: DavUploadKind::Create, item: DavSentItem::Contact(Box::new(contact.clone())) },
                ));
                in_flight_creates.push(((account.id, 1, change.contact), (collection_href.clone(), href.clone())));
                ops.push(DavUploadOp {
                    id: change.contact,
                    kind: DavUploadKind::Create,
                    collection_href,
                    href,
                    etag: String::new(),
                    raw,
                    contacts: true,
                    is_task: false,
                });
            }
            ContactChangeKind::Change => {
                let Some(contact) = s.mailbox.contact(change.contact) else { continue };
                let href = resource_of(if contact.origin.id.is_empty() { &change.remote } else { &contact.origin.id }).to_string();
                if href.is_empty() {
                    continue;
                }
                let etag = contact.origin.change_key.clone();
                let raw = mailcraft_vcard::write(&[contact]);
                sent_ops.push((
                    (account.id, 1, change.contact),
                    DavSent { kind: DavUploadKind::Update, item: DavSentItem::Contact(Box::new(contact.clone())) },
                ));
                ops.push(DavUploadOp {
                    id: change.contact,
                    kind: DavUploadKind::Update,
                    collection_href,
                    href,
                    etag,
                    raw,
                    contacts: true,
                    is_task: false,
                });
            }
            ContactChangeKind::Delete => {
                s.dav_create_uids.remove(&(account.id, 1, change.contact));
                if held_deletions.contains(&change.contact) {
                    continue;
                }
                let href = resource_of(&change.remote).to_string();
                if href.is_empty() {
                    continue;
                }
                let etag = change.base.as_deref().map(|b| b.origin.change_key.clone()).unwrap_or_default();
                if etag.is_empty() {
                    continue;
                }
                sent_ops.push((
                    (account.id, 1, change.contact),
                    DavSent {
                        kind: DavUploadKind::Delete,
                        item: DavSentItem::Contact(Box::new(change.base.as_deref().cloned().unwrap_or_default())),
                    },
                ));
                ops.push(DavUploadOp {
                    id: change.contact,
                    kind: DavUploadKind::Delete,
                    collection_href,
                    href,
                    etag,
                    raw: String::new(),
                    contacts: true,
                    is_task: false,
                });
            }
        }
    }

    let vtodo_cols: Vec<&DavCollectionState> =
        server.collections.iter().filter(|c| !c.contacts && !c.read_only && supports_vtodo(&c.components)).collect();
    if !vtodo_cols.is_empty() {
        let default_vtodo =
            vtodo_cols.iter().find(|c| c.components.iter().any(|k| k == "VTODO")).or_else(|| vtodo_cols.first()).map(|c| c.href.as_str());
        for gone in &s.mailbox.task_gone {
            if gone.account != account.id {
                continue;
            }
            let Some(col) = vtodo_cols.iter().find(|c| c.href == gone.list) else { continue };
            let href = resource_of(&gone.id).to_string();
            if href.is_empty() {
                continue;
            }
            let etag = if !gone.etag.is_empty() {
                gone.etag.clone()
            } else {
                s.dav_seen.get(&account.id).and_then(|seen| seen.get(&href)).map(|r| r.etag.clone()).unwrap_or_default()
            };
            if etag.is_empty() {
                continue;
            }
            ops.push(DavUploadOp {
                id: 0,
                kind: DavUploadKind::Delete,
                collection_href: col.href.clone(),
                href,
                etag,
                raw: String::new(),
                contacts: false,
                is_task: true,
            });
        }
        for task in s.mailbox.tasks.values() {
            if task.origin.account != account.id || task.local_only {
                continue;
            }
            if task.origin.id.is_empty() {
                let Some(collection_href) = (if task.list.is_empty() {
                    if super::tasks_remote::keeps_tasks(&s.mailbox, account.id) { None } else { default_vtodo.map(str::to_string) }
                } else {
                    vtodo_cols.iter().find(|c| c.href == task.list).map(|c| c.href.clone())
                }) else {
                    continue;
                };
                let uuid = create_uid(&mut s.dav_create_uids, (account.id, 2, task.id), TASK_UID_SALT, rev, now);
                let href = format!("{}{uuid}.ics", slash(&collection_href));
                let raw = mailcraft_ical::write(&[], &[task.as_ref()], &opts);
                sent_ops.push(((account.id, 2, task.id), DavSent { kind: DavUploadKind::Create, item: DavSentItem::Task(task.fields()) }));
                in_flight_creates.push(((account.id, 2, task.id), (collection_href.clone(), href.clone())));
                ops.push(DavUploadOp {
                    id: task.id,
                    kind: DavUploadKind::Create,
                    collection_href,
                    href,
                    etag: String::new(),
                    raw,
                    contacts: false,
                    is_task: true,
                });
            } else if task.synced.as_ref() != Some(&task.fields()) {
                let Some(col) = vtodo_cols.iter().find(|c| c.href == task.list) else { continue };
                let href = resource_of(&task.origin.id).to_string();
                if href.is_empty() {
                    continue;
                }
                let etag = task.origin.change_key.clone();
                let raw = mailcraft_ical::write(&[], &[task.as_ref()], &opts);
                sent_ops.push(((account.id, 2, task.id), DavSent { kind: DavUploadKind::Update, item: DavSentItem::Task(task.fields()) }));
                ops.push(DavUploadOp {
                    id: task.id,
                    kind: DavUploadKind::Update,
                    collection_href: col.href.clone(),
                    href,
                    etag,
                    raw,
                    contacts: false,
                    is_task: true,
                });
            }
        }
    }

    if ops.is_empty() {
        return Ok(json!({"upload": null}));
    }
    let email = account.email.trim().to_string();
    let username = if server.username.trim().is_empty() { email.clone() } else { server.username.trim().to_string() };
    let upload = DavUpload {
        account: account.id,
        email,
        username,
        trusted: server.trusted.clone(),
        server: server.identity(&account.email),
        generation: s.dav_generation.get(&account.id).copied().unwrap_or(0),
        ops,
    };
    for (key, snapshot) in sent_ops {
        s.dav_sent.insert(key, snapshot);
    }
    for (key, target) in in_flight_creates {
        s.dav_in_flight_creates.insert(key, target);
    }
    Ok(json!({"upload": upload}))
}

fn uploaded(s: &mut Session, v: &Value) -> CmdResult {
    if !s.dav_writes_on() {
        return Err(fail(NOT_YET));
    }
    let raw = v.get("result").cloned().ok_or_else(|| bad("`result` is required"))?;
    let uploaded: DavUploaded = serde_json::from_value(raw).map_err(|_| bad("`result` is not a DAV upload outcome"))?;
    let owner = super::remote::owner(&s.mailbox, uploaded.account, &uploaded.email)?;
    let account = owner.id;
    let server = owner.dav.clone().ok_or_else(|| fail("this account has no calendar server"))?;
    if uploaded.server != server.identity(&owner.email) || uploaded.generation != s.dav_generation.get(&account).copied().unwrap_or(0) {
        return Err(fail("this upload was made under the calendar server's earlier settings"));
    }

    let (mut applied, mut conflicts, mut gone, mut failed) = (0usize, 0usize, 0usize, 0usize);
    for item in &uploaded.items {
        let ev_pos = s.mailbox.event_changes.iter().position(|c| c.account == account && c.event == item.id);
        let ct_pos = s.mailbox.contact_changes.iter().position(|c| c.account == account && c.contact == item.id);
        let tg_pos = if ev_pos.is_none() && ct_pos.is_none() && !item.href.is_empty() {
            s.mailbox.task_gone.iter().position(|g| g.account == account && resource_of(&g.id) == resource_of(&item.href))
        } else {
            None
        };
        let task_hit = ev_pos.is_none()
            && ct_pos.is_none()
            && tg_pos.is_none()
            && item.id != 0
            && s.mailbox.task(item.id).is_some_and(|t| t.origin.account == account);
        if item.gone {
            if let Some(at) = ev_pos {
                let sent = s.dav_sent.remove(&(account, 0, item.id));
                s.dav_create_uids.remove(&(account, 0, item.id));
                s.dav_in_flight_creates.remove(&(account, 0, item.id));
                if sent.as_ref().is_some_and(|st| st.kind == DavUploadKind::Delete) && s.mailbox.event_changes[at].kind == EventChangeKind::Create {
                    // A DELETE was in flight while Undo restored a Create: keep it queued for the next PUT.
                } else if sent.as_ref().is_some_and(|st| st.kind == DavUploadKind::Delete)
                    && s.mailbox.event_changes[at].kind == EventChangeKind::Update
                {
                    // A DELETE was in flight while Undo restored an Update: re-queue as a Create.
                    if let Ok(e) = s.mailbox.event_mut(item.id) {
                        e.origin.id.clear();
                        e.origin.change_key.clear();
                    }
                    let ch = &mut s.mailbox.event_changes[at];
                    ch.kind = EventChangeKind::Create;
                    ch.remote = String::new();
                    ch.base = None;
                    applied += 1;
                } else {
                    s.mailbox.event_changes.remove(at);
                    let _ = s.mailbox.remove_event(item.id);
                    gone += 1;
                }
            } else if let Some(at) = ct_pos {
                let sent = s.dav_sent.remove(&(account, 1, item.id));
                s.dav_create_uids.remove(&(account, 1, item.id));
                s.dav_in_flight_creates.remove(&(account, 1, item.id));
                if sent.as_ref().is_some_and(|st| st.kind == DavUploadKind::Delete) && s.mailbox.contact_changes[at].kind == ContactChangeKind::Create
                {
                    // A DELETE was in flight while Undo restored a Create: keep it queued for the next PUT.
                } else if sent.as_ref().is_some_and(|st| st.kind == DavUploadKind::Delete)
                    && s.mailbox.contact_changes[at].kind == ContactChangeKind::Change
                {
                    // A DELETE was in flight while Undo restored an Update: re-queue as a Create.
                    if let Ok(c) = s.mailbox.contact_mut(item.id) {
                        c.origin.id.clear();
                        c.origin.change_key.clear();
                    }
                    let ch = &mut s.mailbox.contact_changes[at];
                    ch.kind = ContactChangeKind::Create;
                    ch.remote = String::new();
                    ch.base = None;
                    applied += 1;
                } else {
                    s.mailbox.contact_changes.remove(at);
                    let _ = s.mailbox.remove_contact(item.id);
                    gone += 1;
                }
            } else if let Some(at) = tg_pos {
                s.mailbox.task_gone.remove(at);
                gone += 1;
            } else if task_hit {
                s.dav_sent.remove(&(account, 2, item.id));
                s.dav_create_uids.remove(&(account, 2, item.id));
                s.dav_in_flight_creates.remove(&(account, 2, item.id));
                let _ = s.mailbox.remove_task_quietly(item.id);
                gone += 1;
            } else {
                for tag in [0u8, 1, 2] {
                    s.dav_sent.remove(&(account, tag, item.id));
                    s.dav_create_uids.remove(&(account, tag, item.id));
                    s.dav_in_flight_creates.remove(&(account, tag, item.id));
                }
            }
            continue;
        }
        if item.conflict {
            let mut conflict_href = String::new();
            if let Some(at) = ev_pos {
                let sent = s.dav_sent.remove(&(account, 0, item.id));
                s.dav_create_uids.remove(&(account, 0, item.id));
                s.dav_in_flight_creates.remove(&(account, 0, item.id));
                let edited = (s.mailbox.event_changes[at].kind != EventChangeKind::Delete
                    && sent.as_ref().is_some_and(|st| st.kind == DavUploadKind::Delete))
                    || (s.mailbox.event_changes[at].kind == EventChangeKind::Delete
                        && sent.as_ref().is_some_and(|st| st.kind == DavUploadKind::Update))
                    || matches!(
                        (sent.as_ref(), s.mailbox.event(item.id)),
                        (Some(DavSent { item: DavSentItem::Event(b), .. }), Some(e)) if **b != *e
                    );
                let remote = s.mailbox.event_changes[at].remote.clone();
                if !edited && s.mailbox.event_changes[at].kind != EventChangeKind::Delete {
                    s.mailbox.event_changes.remove(at);
                } else if let Some(base) = s.mailbox.event_changes[at].base.as_mut() {
                    base.origin.change_key.clear();
                }
                let href = if let Ok(e) = s.mailbox.event_mut(item.id) {
                    e.origin.change_key.clear();
                    if e.origin.id.is_empty() { remote } else { resource_of(&e.origin.id).to_string() }
                } else {
                    resource_of(&remote).to_string()
                };
                if !href.is_empty() {
                    forget_seen(s, account, &href);
                    conflict_href = href;
                }
            } else if let Some(at) = ct_pos {
                let sent = s.dav_sent.remove(&(account, 1, item.id));
                s.dav_create_uids.remove(&(account, 1, item.id));
                s.dav_in_flight_creates.remove(&(account, 1, item.id));
                let edited = (s.mailbox.contact_changes[at].kind != ContactChangeKind::Delete
                    && sent.as_ref().is_some_and(|st| st.kind == DavUploadKind::Delete))
                    || (s.mailbox.contact_changes[at].kind == ContactChangeKind::Delete
                        && sent.as_ref().is_some_and(|st| st.kind == DavUploadKind::Update))
                    || matches!(
                        (sent.as_ref(), s.mailbox.contact(item.id)),
                        (Some(DavSent { item: DavSentItem::Contact(b), .. }), Some(c)) if **b != *c
                    );
                let remote = s.mailbox.contact_changes[at].remote.clone();
                if !edited && s.mailbox.contact_changes[at].kind != ContactChangeKind::Delete {
                    s.mailbox.contact_changes.remove(at);
                } else if let Some(base) = s.mailbox.contact_changes[at].base.as_mut() {
                    base.origin.change_key.clear();
                }
                let href = if let Ok(c) = s.mailbox.contact_mut(item.id) {
                    c.origin.change_key.clear();
                    if c.origin.id.is_empty() { remote } else { resource_of(&c.origin.id).to_string() }
                } else {
                    resource_of(&remote).to_string()
                };
                if !href.is_empty() {
                    forget_seen(s, account, &href);
                    conflict_href = href;
                }
            } else if let Some(at) = tg_pos {
                let _sent = s.dav_sent.remove(&(account, 2, item.id));
                s.dav_create_uids.remove(&(account, 2, item.id));
                s.dav_in_flight_creates.remove(&(account, 2, item.id));
                let id_href = resource_of(&s.mailbox.task_gone[at].id).to_string();
                s.mailbox.task_gone[at].etag.clear();
                if !id_href.is_empty() {
                    forget_seen(s, account, &id_href);
                    conflict_href = id_href;
                }
            } else if task_hit && let Ok(t) = s.mailbox.task_mut(item.id) {
                let sent = s.dav_sent.remove(&(account, 2, item.id));
                s.dav_create_uids.remove(&(account, 2, item.id));
                s.dav_in_flight_creates.remove(&(account, 2, item.id));
                t.origin.change_key.clear();
                let synced_fields = match sent {
                    Some(DavSent { item: DavSentItem::Task(fields), .. }) if fields != t.fields() => fields,
                    _ => t.fields(),
                };
                t.synced = Some(synced_fields);
                let href = resource_of(&t.origin.id).to_string();
                if !href.is_empty() {
                    forget_seen(s, account, &href);
                    conflict_href = href;
                }
            }
            if !item.href.is_empty() {
                let href = resource_of(&item.href);
                forget_seen(s, account, href);
                if conflict_href.is_empty() {
                    conflict_href = href.to_string();
                }
            }
            if !conflict_href.is_empty()
                && let Ok(acc) = s.mailbox.account_mut(account)
                && let Some(dav) = acc.dav.as_mut()
            {
                for col in dav.collections.iter_mut().filter(|c| within(&c.href, &conflict_href)) {
                    col.sync_token.clear();
                    col.ctag.clear();
                }
            }
            conflicts += 1;
            continue;
        }
        if item.problem != DavProblem::None {
            failed += 1;
            continue;
        }
        let final_href = if !item.new_href.is_empty() { item.new_href.as_str() } else { item.href.as_str() };
        if let Some(at) = ev_pos {
            s.dav_create_uids.remove(&(account, 0, item.id));
            s.dav_in_flight_creates.remove(&(account, 0, item.id));
            let kind = s.mailbox.event_changes[at].kind;
            let sent = s.dav_sent.remove(&(account, 0, item.id));
            if kind == EventChangeKind::Delete {
                if sent.as_ref().is_some_and(|st| st.kind == DavUploadKind::Update) {
                    if let Some(ch) = s.mailbox.event_changes.get_mut(at) {
                        if !final_href.is_empty() {
                            ch.remote = final_href.to_string();
                        }
                        if let Some(base) = ch.base.as_mut() {
                            if !final_href.is_empty() {
                                base.origin.id = final_href.to_string();
                            }
                            base.origin.change_key = item.new_etag.clone();
                        } else if let Some(DavSent { item: DavSentItem::Event(mut b), .. }) = sent {
                            if !final_href.is_empty() {
                                b.origin.id = final_href.to_string();
                            }
                            b.origin.change_key = item.new_etag.clone();
                            ch.base = Some(b);
                        }
                    }
                } else {
                    s.mailbox.event_changes.remove(at);
                }
                applied += 1;
            } else if sent.as_ref().is_some_and(|st| st.kind == DavUploadKind::Delete) {
                // A DELETE was in flight while Undo restored a Create/change: keep it queued for the next PUT.
            } else {
                let unchanged = match (sent.as_ref(), s.mailbox.event(item.id)) {
                    (Some(DavSent { item: DavSentItem::Event(b), .. }), Some(e)) => **b == *e,
                    (None, _) => true,
                    _ => false,
                };
                if let Ok(e) = s.mailbox.event_mut(item.id) {
                    if !final_href.is_empty() {
                        e.origin.id = final_href.to_string();
                    }
                    e.origin.change_key = item.new_etag.clone();
                }
                if unchanged {
                    s.mailbox.event_changes.remove(at);
                } else if let Some(ch) = s.mailbox.event_changes.get_mut(at)
                    && ch.kind == EventChangeKind::Create
                {
                    ch.kind = EventChangeKind::Update;
                    if !final_href.is_empty() {
                        ch.remote = final_href.to_string();
                    }
                    if let Some(DavSent { item: DavSentItem::Event(mut b), .. }) = sent {
                        if !final_href.is_empty() {
                            b.origin.id = final_href.to_string();
                        }
                        b.origin.change_key = item.new_etag.clone();
                        ch.base = Some(b);
                    }
                }
                applied += 1;
            }
        } else if let Some(at) = ct_pos {
            s.dav_create_uids.remove(&(account, 1, item.id));
            s.dav_in_flight_creates.remove(&(account, 1, item.id));
            let kind = s.mailbox.contact_changes[at].kind;
            let sent = s.dav_sent.remove(&(account, 1, item.id));
            if kind == ContactChangeKind::Delete {
                if sent.as_ref().is_some_and(|st| st.kind == DavUploadKind::Update) {
                    if let Some(ch) = s.mailbox.contact_changes.get_mut(at) {
                        if !final_href.is_empty() {
                            ch.remote = final_href.to_string();
                        }
                        if let Some(base) = ch.base.as_mut() {
                            if !final_href.is_empty() {
                                base.origin.id = final_href.to_string();
                            }
                            base.origin.change_key = item.new_etag.clone();
                        } else if let Some(DavSent { item: DavSentItem::Contact(mut b), .. }) = sent {
                            if !final_href.is_empty() {
                                b.origin.id = final_href.to_string();
                            }
                            b.origin.change_key = item.new_etag.clone();
                            ch.base = Some(b);
                        }
                    }
                } else {
                    s.mailbox.contact_changes.remove(at);
                }
                applied += 1;
            } else if sent.as_ref().is_some_and(|st| st.kind == DavUploadKind::Delete) {
                // A DELETE was in flight while Undo restored a Create/change: keep it queued for the next PUT.
            } else {
                let unchanged = match (sent.as_ref(), s.mailbox.contact(item.id)) {
                    (Some(DavSent { item: DavSentItem::Contact(b), .. }), Some(c)) => **b == *c,
                    (None, _) => true,
                    _ => false,
                };
                if let Ok(c) = s.mailbox.contact_mut(item.id) {
                    if !final_href.is_empty() {
                        c.origin.id = final_href.to_string();
                    }
                    c.origin.change_key = item.new_etag.clone();
                }
                if unchanged {
                    s.mailbox.contact_changes.remove(at);
                } else if let Some(ch) = s.mailbox.contact_changes.get_mut(at)
                    && ch.kind == ContactChangeKind::Create
                {
                    ch.kind = ContactChangeKind::Change;
                    if !final_href.is_empty() {
                        ch.remote = final_href.to_string();
                    }
                    if let Some(DavSent { item: DavSentItem::Contact(mut b), .. }) = sent {
                        if !final_href.is_empty() {
                            b.origin.id = final_href.to_string();
                        }
                        b.origin.change_key = item.new_etag.clone();
                        ch.base = Some(b);
                    }
                }
                applied += 1;
            }
        } else if let Some(at) = tg_pos {
            s.dav_create_uids.remove(&(account, 2, item.id));
            s.dav_in_flight_creates.remove(&(account, 2, item.id));
            let sent = if item.id != 0 { s.dav_sent.remove(&(account, 2, item.id)) } else { None };
            if sent.as_ref().is_some_and(|st| st.kind == DavUploadKind::Update) {
                if let Some(g) = s.mailbox.task_gone.get_mut(at) {
                    if !final_href.is_empty() {
                        g.id = final_href.to_string();
                    }
                    g.etag = item.new_etag.clone();
                }
            } else {
                s.mailbox.task_gone.remove(at);
            }
            applied += 1;
        } else if task_hit {
            s.dav_create_uids.remove(&(account, 2, item.id));
            s.dav_in_flight_creates.remove(&(account, 2, item.id));
            let sent = s.dav_sent.remove(&(account, 2, item.id));
            if let Ok(t) = s.mailbox.task_mut(item.id) {
                if !final_href.is_empty() {
                    t.origin.id = final_href.to_string();
                    if t.list.is_empty()
                        && let Some(col) = server.collections.iter().find(|c| !c.contacts && within(&c.href, final_href))
                    {
                        t.list = col.href.clone();
                    }
                }
                t.origin.change_key = item.new_etag.clone();
                let synced_fields = match sent {
                    Some(DavSent { item: DavSentItem::Task(fields), .. }) if fields != t.fields() => fields,
                    _ => t.fields(),
                };
                t.synced = Some(synced_fields);
            }
            applied += 1;
        } else if let Some((_, target_href)) = s.dav_in_flight_creates.remove(&(account, 0, item.id)) {
            s.dav_create_uids.remove(&(account, 0, item.id));
            let resolved_href = if !final_href.is_empty() { final_href.to_string() } else { target_href };
            let base = match s.dav_sent.remove(&(account, 0, item.id)) {
                Some(DavSent { item: DavSentItem::Event(mut b), .. }) => {
                    b.origin.id = resolved_href.clone();
                    b.origin.change_key = item.new_etag.clone();
                    Some(b)
                }
                _ => None,
            };
            s.mailbox.event_changes.push(EventChange {
                account,
                kind: EventChangeKind::Delete,
                event: item.id,
                remote: resolved_href,
                base,
                ..Default::default()
            });
            applied += 1;
        } else if let Some((collection_href, target_href)) = s.dav_in_flight_creates.remove(&(account, 1, item.id)) {
            s.dav_create_uids.remove(&(account, 1, item.id));
            let resolved_href = if !final_href.is_empty() { final_href.to_string() } else { target_href };
            let (folder, base) = match s.dav_sent.remove(&(account, 1, item.id)) {
                Some(DavSent { item: DavSentItem::Contact(mut b), .. }) => {
                    let folder = b.folder;
                    b.origin.id = resolved_href.clone();
                    b.origin.change_key = item.new_etag.clone();
                    (folder, Some(b))
                }
                _ => {
                    let folder = s.mailbox.contact_folders.iter().find(|f| f.account == account && f.remote == collection_href).map_or(0, |f| f.id);
                    (folder, None)
                }
            };
            s.mailbox.contact_changes.push(ContactChange {
                account,
                kind: ContactChangeKind::Delete,
                contact: item.id,
                folder,
                remote: resolved_href,
                base,
                ..Default::default()
            });
            applied += 1;
        } else if let Some((collection_href, target_href)) = s.dav_in_flight_creates.remove(&(account, 2, item.id)) {
            s.dav_create_uids.remove(&(account, 2, item.id));
            s.dav_sent.remove(&(account, 2, item.id));
            let resolved_href = if !final_href.is_empty() { final_href.to_string() } else { target_href };
            s.mailbox.task_gone.push(TaskGone { account, id: resolved_href, list: collection_href, etag: item.new_etag.clone() });
            applied += 1;
        }
    }
    if applied + gone + conflicts > 0 {
        s.dirty = true;
        s.mailbox_changed();
    }
    Ok(json!({"applied": applied, "conflicts": conflicts, "gone": gone, "failed": failed}))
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
    let keeps_graph_tasks = s.mailbox.account(account).is_some_and(|a| a.keeps_tasks());
    let task_ids: Vec<Id> = s
        .mailbox
        .tasks
        .values()
        .filter(|t| {
            t.origin.account == account && (hrefs.contains(t.list.as_str()) || (t.origin.id.is_empty() && t.list.is_empty() && !keeps_graph_tasks))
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
    s.mailbox.task_gone.retain(|g| !(g.account == account && hrefs.contains(g.list.as_str())));
    if s.mailbox.task_gone.len() != gone_before {
        tasks_changed = true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if some_stay && let Some(file) = s.path.clone() {
        let events = s.mailbox.events.values().filter(|e| e.origin.account == account && !e.origin.id.is_empty());
        crate::dav_raw::sweep(&file, account, &events.map(|e| resource_of(&e.origin.id).to_string()).collect());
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

/// What the session knows of the account's calendar server goes, whatever becomes of what it gave:
/// a read asked for before this is not taken in (even when the settings come back as they were),
/// when it was listed, asked and what it was seen to have are forgotten, and the documents kept
/// as they came are dropped. Every path that drops an account's settings comes here (#2419).
pub(super) fn forget_server(s: &mut Session, account: Id) {
    forget_asked(s, account);
    s.dav_seen.remove(&account);
    s.dav_sent.retain(|(acc, _, _), _| *acc != account);
    s.dav_create_uids.retain(|(acc, _, _), _| *acc != account);
    s.dav_in_flight_creates.retain(|(acc, _, _), _| *acc != account);
    s.dav_contacts.forget(account);
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(file) = s.path.clone() {
        crate::dav_raw::drop_all(&file, account);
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
                && (a.contacts_in_dav() || a.dav.as_ref().is_some_and(|d| !d.calendar_homes.is_empty()))
                && wanted.is_none_or(|id| id == a.id)
                && !skip.contains(&a.id)
        })
        .min_by_key(|a| (s.dav_asked.get(&a.id).map_or(i64::MIN, |(at, _)| *at), a.id))
        .ok_or_else(|| fail("no account has a calendar and contacts server"))?;
    let Some(server) = account.dav.as_ref() else { return Err(fail("no account has a calendar and contacts server")) };
    let now = s.now();
    let listed = s.dav_listed.get(&account.id).copied().unwrap_or(0);
    let relist = v.get("relist").and_then(Value::as_bool).unwrap_or(false);
    let contacts_allowed = account.may_have_contacts_in_dav();
    let calendars: Vec<&DavCollectionState> = server.collections.iter().filter(|c| !c.contacts).take(DavServer::MAX_COLLECTIONS).collect();
    let addressbooks: Vec<&DavCollectionState> =
        if contacts_allowed { server.collections.iter().filter(|c| c.contacts).take(DavServer::MAX_COLLECTIONS).collect() } else { Vec::new() };
    let list_homes = relist || (calendars.is_empty() && addressbooks.is_empty()) || now.saturating_sub(listed) >= RELIST_AFTER || listed > now;
    // (Only a collection with a calendar or contacts folder here is read: one that found no room is never fetched.)
    let held: HashSet<&str> = s.mailbox.calendars.iter().filter(|c| c.origin.account == account.id).map(|c| c.origin.id.as_str()).collect();
    let held_books: HashSet<&str> =
        s.mailbox.contact_folders.iter().filter(|f| f.account == account.id && !f.remote.is_empty()).map(|f| f.remote.as_str()).collect();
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
                contacts: false,
                is_task: supports_vtodo(&state.components) && !state.components.is_empty() && !state.components.iter().any(|k| k == "VEVENT"),
            }
        })
        .chain(addressbooks.iter().filter(|state| held_books.contains(state.href.as_str())).map(|state| DavAskCollection {
            href: state.href.clone(),
            sync_token: state.sync_token.clone(),
            ctag: state.ctag.clone(),
            known: Vec::new(),
            contacts: true,
            is_task: false,
        }))
        .collect();
    // (Each collection in its turn is the first: one that uses up what a run brings, every time,
    // keeps none of the others waiting for good.)
    let times = s.dav_asked.get(&account.id).map_or(0, |(_, times)| *times);
    let first = times.checked_rem(collections.len()).unwrap_or(0);
    collections.rotate_left(first);
    // What is here, by collection, in one look at the events and contacts: a read (and one that goes on after a
    // read that stopped short) fetches only what is new or changed. A resource the server gave no
    // ETag for is left out once a day, so that it is read again.
    let by_calendar: HashMap<Id, usize> = s
        .mailbox
        .calendars
        .iter()
        .filter(|c| c.origin.account == account.id)
        .filter_map(|c| collections.iter().position(|ask| !ask.contacts && ask.href == c.origin.id).map(|at| (c.id, at)))
        .collect();
    let by_contact_folder: HashMap<Id, usize> = s
        .mailbox
        .contact_folders
        .iter()
        .filter(|f| f.account == account.id && !f.remote.is_empty())
        .filter_map(|f| collections.iter().position(|ask| ask.contacts && ask.href == f.remote).map(|at| (f.id, at)))
        .collect();
    let read_in = s.dav_seen.get(&account.id);
    // (Without an ETag, a resource is read again once a day.)
    let due = |href: &str, etag: &str| {
        etag.is_empty() && read_in.and_then(|f| f.get(href)).is_none_or(|r| now.saturating_sub(r.at) >= REREAD_AFTER || r.at > now)
    };
    let mut seen: Vec<HashSet<&str>> = vec![HashSet::new(); collections.len()];
    // What was read in without giving an event or contact here: it is here too, as far as fetching goes. It
    // is named first: a new version that gave no item (a document that can't be read) is what
    // the server has now, not the item kept of the version before, which would otherwise be
    // fetched again at every run.
    let needs_task_init: Vec<bool> = collections
        .iter()
        .map(|ask| {
            !ask.contacts
                && server
                    .collections
                    .iter()
                    .find(|c| !c.contacts && c.href == ask.href)
                    .is_some_and(|c| supports_vtodo(&c.components) && !c.tasks_synced)
        })
        .collect();
    let by_href: HashMap<String, usize> = collections.iter().enumerate().map(|(at, c)| (c.href.clone(), at)).collect();
    for (href, r) in read_in.into_iter().flatten().filter(|(_, r)| r.bare) {
        let Some(&at) = by_href.get(r.collection.as_str()) else { continue };
        if needs_task_init.get(at).copied().unwrap_or(false) {
            continue;
        }
        let (Some(ask), Some(seen)) = (collections.get_mut(at), seen.get_mut(at)) else { continue };
        if ask.known.len() < MAX_KNOWN && seen.insert(href.as_str()) && !due(href, &r.etag) {
            ask.known.push(DavKnown { href: href.clone(), etag: r.etag.clone() });
        }
    }
    for event in s.mailbox.events.values().filter(|e| e.origin.account == account.id && !e.origin.id.is_empty()) {
        let (Some(&at), href) = (by_calendar.get(&event.calendar), resource_of(&event.origin.id)) else { continue };
        let (Some(ask), Some(seen)) = (collections.get_mut(at), seen.get_mut(at)) else { continue };
        if href.is_empty() || ask.known.len() >= MAX_KNOWN || !seen.insert(href) {
            continue;
        }
        let etag = &event.origin.change_key;
        if !due(href, etag) {
            ask.known.push(DavKnown { href: href.to_string(), etag: etag.clone() });
        }
    }
    for contact in s.mailbox.contacts.values().filter(|c| c.origin.account == account.id && !c.origin.id.is_empty()) {
        let (Some(&at), href) = (by_contact_folder.get(&contact.folder), resource_of(&contact.origin.id)) else { continue };
        let (Some(ask), Some(seen)) = (collections.get_mut(at), seen.get_mut(at)) else { continue };
        if href.is_empty() || ask.known.len() >= MAX_KNOWN || !seen.insert(href) {
            continue;
        }
        let etag = &contact.origin.change_key;
        if !due(href, etag) {
            ask.known.push(DavKnown { href: href.to_string(), etag: etag.clone() });
        }
    }
    for task in s.mailbox.tasks.values().filter(|t| t.origin.account == account.id && !t.origin.id.is_empty() && !t.list.is_empty()) {
        let Some(&at) = by_href.get(task.list.as_str()) else { continue };
        let href = resource_of(&task.origin.id);
        let (Some(ask), Some(seen)) = (collections.get_mut(at), seen.get_mut(at)) else { continue };
        if ask.contacts || href.is_empty() || ask.known.len() >= MAX_KNOWN || !seen.insert(href) {
            continue;
        }
        let etag = &task.origin.change_key;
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
        contact_homes: if contacts_allowed { server.contact_homes.clone() } else { Vec::new() },
        contacts: false,
        list_homes,
        server: server.identity(&account.email),
        collections,
        no_room: s.mailbox.calendars.len() >= MAX_CALENDARS,
        contacts_no_room: s.mailbox.contact_folders.iter().filter(|f| f.account == account.id).count() >= MAX_CONTACT_FOLDERS,
        generation: s.dav_generation.get(&account.id).copied().unwrap_or(0),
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

/// Whether `raw` is a whole `VCARD`: it begins with one and ends it.
fn whole_vcard(raw: &str) -> bool {
    let mut lines = raw.trim_start_matches('\u{feff}').lines().map(str::trim).filter(|l| !l.is_empty());
    lines.next().is_some_and(|l| l.eq_ignore_ascii_case("BEGIN:VCARD")) && lines.next_back().is_some_and(|l| l.eq_ignore_ascii_case("END:VCARD"))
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
    let (account, _) = settings_of(s, download)?;
    let mut took = Took::default();
    let offset_at = super::remote::offset_of(s);
    let now = s.now();
    let file = s.path.clone();
    let mut docs = Docs { file: file.as_deref(), account, store: None };
    let mut changed = false;
    let contacts_allowed = s.mailbox.account(account).is_some_and(mailcraft_model::Account::may_have_contacts_in_dav);
    let homes = s.mailbox.account(account).map(mailcraft_model::Account::dav_read_origins).unwrap_or_default();
    let ok_collection = |href: &str| DavServer::check_home(href).is_ok() && origin_of(href).is_some_and(|o| homes.contains(&o));

    if let Some(listing) = &download.listing {
        changed |= take_listing(s, account, listing, contacts_allowed, &ok_collection, &mut took, file.as_deref());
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
    let pending: HashSet<Id> = s.mailbox.event_changes.iter().map(|c| c.event).collect();
    let pending_contacts: HashSet<Id> = s.mailbox.contact_changes.iter().map(|c| c.contact).collect();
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
        if !ok_collection(&state.href) || read.state != DavReadState::Read {
            continue;
        }
        reads += 1;
        if reads > DavServer::MAX_COLLECTIONS {
            break;
        }
        let read_in = if state.contacts {
            if !contacts_allowed {
                took.skipped += 1;
                continue;
            }
            let Some(folder) = s.mailbox.contact_folders.iter().find(|f| f.account == account && f.remote == state.href).map(|f| f.id) else {
                took.skipped += 1;
                continue;
            };
            take_contacts_read(s, account, folder, &state.href, now, &pending_contacts, read, &offset_at, &mut docs, &mut took)
        } else {
            let calendar = s.mailbox.calendars.iter().find(|c| c.origin.account == account && c.origin.id == state.href).map(|c| c.id);
            let vtodo = supports_vtodo(&state.components);
            if calendar.is_none() && !vtodo {
                took.skipped += 1;
                continue;
            }
            let mut combined = ReadIn { changed: false, all: true };
            if let Some(calendar) = calendar {
                let to = Target { account, calendar, collection: &state.href, now, pending: &pending };
                let ev_in = take_read(s, to, read, &offset_at, &mut docs, &mut room, &mut took);
                combined.changed |= ev_in.changed;
                combined.all &= ev_in.all;
            }
            if vtodo {
                let task_in = take_tasks_read(s, account, &state.href, now, calendar.is_some(), read, &offset_at, &mut docs, &mut took);
                combined.changed |= task_in.changed;
                combined.all &= task_in.all;
            }
            combined
        };
        changed |= read_in.changed;
        // The state moves with what was taken in, and only when all of it was: a change that
        // found no room here is asked for again, from where the token was.
        if !read_in.all {
            continue;
        }
        let token = if read.sync_token.chars().count() <= DavServer::MAX_TOKEN { read.sync_token.clone() } else { String::new() };
        let tag = if read.ctag.chars().count() <= DavServer::MAX_TOKEN { read.ctag.clone() } else { String::new() };
        if let Some(d) = s.mailbox.account_mut(account)?.dav.as_mut()
            && let Some(c) = d.collections.iter_mut().find(|c| c.href == read.href && c.contacts == state.contacts)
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
    contacts_allowed: bool,
    ok_collection: &dyn Fn(&str) -> bool,
    took: &mut Took,
    file: Option<&std::path::Path>,
) -> bool {
    let mut changed = false;
    let writes_on = s.dav_writes_on();
    let mut whole = listing.complete
        && !listing.capped
        && listing.calendars.len() <= DavServer::MAX_COLLECTIONS
        && listing.task_lists.len() <= DavServer::MAX_COLLECTIONS;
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
    let mut whole_books = contacts_allowed
        && !listing.capped
        && listing.addressbooks.len() <= DavServer::MAX_COLLECTIONS
        && (listing.contact_homes_listed || (listing.complete && !listing.addressbooks.is_empty()));
    let mut listed_books: Vec<&mailcraft_model::DavCalendar> = Vec::new();
    if contacts_allowed {
        for book in listing.addressbooks.iter().take(DavServer::MAX_COLLECTIONS) {
            if !ok_collection(&book.href) {
                took.skipped += 1;
                whole_books = false;
            } else if listed_books.iter().all(|l| l.href != book.href) {
                listed_books.push(book);
            }
        }
    } else {
        took.skipped += listing.addressbooks.len();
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
            let ids: HashSet<Id> = s.mailbox.calendars.iter().filter(|c| c.origin.account == account && c.origin.id == href).map(|c| c.id).collect();
            // (Only what the server gave goes, as when the server is put away: anything else in
            // the calendar stays, and the calendar with it, as the mailbox's own.)
            let events: Vec<Id> = s
                .mailbox
                .events
                .values()
                .filter(|e| ids.contains(&e.calendar) && e.origin.account == account && !e.origin.id.is_empty())
                .map(|e| e.id)
                .collect();
            let tasks: Vec<Id> =
                s.mailbox.tasks.values().filter(|t| t.origin.account == account && t.list == href && !t.origin.id.is_empty()).map(|t| t.id).collect();
            // (A collection with something in it that waits to be sent stays until that is settled.)
            let task_pending = writes_on && tasks.iter().any(|tid| s.mailbox.task(*tid).is_some_and(|t| t.synced.as_ref() != Some(&t.fields())));
            if events.iter().any(|e| pending.contains(e)) || task_pending {
                continue;
            }
            for event in events {
                let _ = s.mailbox.remove_event(event);
                took.removed += 1;
            }
            for task in tasks {
                if s.mailbox.remove_task_quietly(task).is_ok() {
                    took.removed += 1;
                }
            }
            let in_use: HashSet<Id> = s.mailbox.events.values().map(|e| e.calendar).filter(|c| ids.contains(c)).collect();
            for c in s.mailbox.calendars.iter_mut().filter(|c| in_use.contains(&c.id)) {
                c.origin = Origin::default();
                c.rights = Rights::default();
            }
            s.mailbox.calendars.retain(|c| !ids.contains(&c.id) || in_use.contains(&c.id));
            if let Ok(a) = s.mailbox.account_mut(account)
                && let Some(d) = a.dav.as_mut()
            {
                d.collections.retain(|c| c.href != href);
            }
            if let Some(read_in) = s.dav_seen.get_mut(&account) {
                read_in.retain(|_, r| r.collection != href);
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
                if (&c.name, c.color, c.read_only, &c.components) != (&name, item.color, item.read_only, &components) {
                    (c.name, c.color, c.read_only, c.components) = (name.clone(), item.color, item.read_only, components);
                    changed = true;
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
        // The calendar here: editable when the server allows it and DAV writes are switched on.
        let rights = if !item.read_only && writes_on { Rights::Edit } else { Rights::Read };
        let mailbox = &mut s.mailbox;
        match mailbox.calendars.iter().position(|c| c.origin.account == account && c.origin.id == item.href) {
            Some(at) => {
                if let Some(c) = mailbox.calendars.get_mut(at) {
                    let color = item.color.unwrap_or(c.color);
                    if (&c.name, c.color, c.rights) != (&name, color, rights) {
                        (c.name, c.color, c.rights) = (name.clone(), color, rights);
                        took.calendars += 1;
                    }
                }
            }
            None if mailbox.calendars.len() < MAX_CALENDARS => {
                // (Read from the start, whatever one before it was read up to: its state may have
                // been kept when that calendar went, as 0.17.1 could.)
                if let Some(d) = mailbox.account_mut(account).ok().and_then(|a| a.dav.as_mut())
                    && let Some(c) = d.collections.iter_mut().find(|c| c.href == item.href && !c.contacts)
                {
                    c.sync_token.clear();
                    c.ctag.clear();
                }
                let color = item.color.unwrap_or_else(|| super::calendar::next_color(mailbox));
                let id = mailbox.alloc_id();
                let origin = Origin { account, id: item.href.clone(), ..Default::default() };
                mailbox.calendars.push(Calendar { id, name, color, visible: true, origin, rights, ..Default::default() });
                took.calendars += 1;
            }
            None => took.skipped += 1,
        }
    }
    for item in &listed_tasks {
        let name: String = mailcraft_names::incoming(&item.name, mailcraft_model::MAX_NAME).unwrap_or_default();
        let name = if name.trim().is_empty() { "Tasks".to_string() } else { name.trim().to_string() };
        let components: Vec<String> =
            if item.components.is_empty() { vec!["VTODO".to_string()] } else { item.components.iter().take(16).cloned().collect() };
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
    if whole_books {
        let keep: HashSet<&str> = listed_books.iter().map(|l| l.href.as_str()).collect();
        let gone: Vec<String> = s
            .mailbox
            .account(account)
            .and_then(|a| a.dav.as_ref())
            .map(|d| d.collections.iter().filter(|c| c.contacts && !keep.contains(c.href.as_str())).map(|c| c.href.clone()).collect())
            .unwrap_or_default();
        let pending: HashSet<Id> = s.mailbox.contact_changes.iter().map(|c| c.contact).collect();
        for href in gone {
            let ids: HashSet<Id> = s.mailbox.contact_folders.iter().filter(|f| f.account == account && f.remote == href).map(|f| f.id).collect();
            let contacts: Vec<Id> = s
                .mailbox
                .contacts
                .values()
                .filter(|c| ids.contains(&c.folder) && c.origin.account == account && !c.origin.id.is_empty())
                .map(|c| c.id)
                .collect();
            if contacts.iter().any(|c| pending.contains(c)) {
                continue;
            }
            for contact in contacts {
                let _ = s.mailbox.remove_contact(contact);
                took.removed += 1;
            }
            let rest: Vec<Id> = s.mailbox.contacts.values().filter(|c| ids.contains(&c.folder)).map(|c| c.id).collect();
            for id in rest {
                if let Ok(c) = s.mailbox.contact_mut(id) {
                    c.folder = 0;
                    c.origin = Origin::default();
                }
            }
            s.mailbox.contact_changes.retain(|ch| !(ch.account == account && ids.contains(&ch.folder) && ch.kind == ContactChangeKind::Create));
            s.mailbox.contact_folders.retain(|f| !ids.contains(&f.id));
            if let Ok(a) = s.mailbox.account_mut(account)
                && let Some(d) = a.dav.as_mut()
            {
                d.collections.retain(|c| !(c.contacts && c.href == href));
            }
            if let Some(read_in) = s.dav_seen.get_mut(&account) {
                read_in.retain(|_, r| r.collection != href);
            }
            took.calendars += 1;
            changed = true;
        }
    }
    for item in &listed_books {
        let name: String = mailcraft_names::incoming(&item.name, mailcraft_model::MAX_NAME).unwrap_or_default();
        let name = if name.trim().is_empty() { "Contacts".to_string() } else { name.trim().to_string() };
        let here = s.mailbox.contact_folders.iter().any(|f| f.account == account && f.remote == item.href);
        let folder_count = s.mailbox.contact_folders.iter().filter(|f| f.account == account).count();
        if !here && folder_count >= MAX_CONTACT_FOLDERS {
            took.skipped += 1;
            took.full = true;
            continue;
        }
        let Ok(a) = s.mailbox.account_mut(account) else { return changed };
        let Some(d) = a.dav.as_mut() else { return changed };
        let room = d.collections.len() < DavServer::MAX_COLLECTIONS;
        match d.collections.iter_mut().find(|c| c.contacts && c.href == item.href) {
            Some(c) => {
                if (&c.name, c.color, c.read_only) != (&name, item.color, item.read_only) {
                    (c.name, c.color, c.read_only) = (name.clone(), item.color, item.read_only);
                    changed = true;
                }
            }
            None if room => {
                d.collections.push(DavCollectionState {
                    href: item.href.clone(),
                    name: name.clone(),
                    color: item.color,
                    read_only: item.read_only,
                    contacts: true,
                    ..Default::default()
                });
                changed = true;
            }
            None => {
                took.skipped += 1;
                continue;
            }
        }
        let writable = !item.read_only && writes_on;
        let mailbox = &mut s.mailbox;
        match mailbox.contact_folders.iter().position(|f| f.account == account && f.remote == item.href) {
            Some(at) => {
                if let Some(f) = mailbox.contact_folders.get_mut(at)
                    && (&f.name, f.writable) != (&name, writable)
                {
                    (f.name, f.writable) = (name.clone(), writable);
                    took.calendars += 1;
                }
            }
            None => {
                if let Some(d) = mailbox.account_mut(account).ok().and_then(|a| a.dav.as_mut())
                    && let Some(c) = d.collections.iter_mut().find(|c| c.href == item.href && c.contacts)
                {
                    c.sync_token.clear();
                    c.ctag.clear();
                }
                if mailbox.add_contact_folder(ContactFolder { account, remote: item.href.clone(), name, writable, ..Default::default() }).is_some() {
                    took.calendars += 1;
                } else {
                    took.skipped += 1;
                }
            }
        }
    }
    if whole || whole_books {
        sweep(s, account, file);
    }
    changed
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
    let mut queue_changed = false;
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
                None if s.mailbox.event_changes.iter().any(|c| {
                    c.account == account
                        && c.kind == EventChangeKind::Delete
                        && c.base.as_deref().is_none_or(|b| b.calendar == calendar)
                        && resource_of(&c.remote) == resource_of(&change.href)
                }) => {}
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
            let had = s.mailbox.event_changes.len();
            s.mailbox.event_changes.retain(|c| {
                !(c.account == account
                    && c.kind == EventChangeKind::Delete
                    && c.base.as_deref().is_none_or(|b| b.calendar == calendar)
                    && resource_of(&c.remote) == resource_of(&change.href))
            });
            queue_changed |= s.mailbox.event_changes.len() != had;
            forget_seen(s, account, &change.href);
        } else if partly {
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
            if !change.etag.is_empty() {
                for ch in &mut s.mailbox.event_changes {
                    if ch.account == account
                        && ch.kind == EventChangeKind::Delete
                        && ch.base.as_deref().is_none_or(|b| b.calendar == calendar)
                        && resource_of(&ch.remote) == resource_of(&change.href)
                        && let Some(base) = ch.base.as_mut()
                        && base.origin.change_key != change.etag
                    {
                        base.origin.change_key = change.etag.clone();
                        queue_changed = true;
                    }
                }
            }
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
    if read.members.as_ref().is_some_and(|m| m.len() > MAX_RESOURCES) {
        all = false;
    }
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
        let had = s.mailbox.event_changes.len();
        s.mailbox.event_changes.retain(|c| {
            !(c.account == account
                && c.kind == EventChangeKind::Delete
                && c.base.as_deref().is_some_and(|b| b.calendar == calendar)
                && !present.contains(resource_of(&c.remote)))
        });
        queue_changed |= s.mailbox.event_changes.len() != had;
    }
    ReadIn { changed: queue_changed || (took.added, took.updated, took.removed) != before, all }
}

/// Takes in what one CalDAV collection's read brought for `VTODO` tasks.
#[allow(clippy::too_many_arguments)]
fn take_tasks_read(
    s: &mut Session,
    account: Id,
    collection: &str,
    now: i64,
    has_calendar: bool,
    read: &DavRead,
    offset_at: &dyn Fn(i64) -> i32,
    docs: &mut Docs<'_>,
    took: &mut Took,
) -> ReadIn {
    let writes_on = s.dav_writes_on();
    let mut here: HashMap<String, Id> = HashMap::new();
    let mut of_resource: HashMap<String, Vec<String>> = HashMap::new();
    for task in s.mailbox.tasks.values().filter(|t| t.origin.account == account && t.list == collection && !t.origin.id.is_empty()) {
        here.insert(task.origin.id.clone(), task.id);
        of_resource.entry(resource_of(&task.origin.id).to_string()).or_default().push(task.origin.id.clone());
    }
    let gone_ids: HashSet<String> = s.mailbox.task_gone.iter().filter(|g| g.account == account).map(|g| g.id.clone()).collect();
    let is_pending = |s: &Session, id: Id| -> bool { writes_on && s.mailbox.task(id).is_some_and(|t| t.synced.as_ref() != Some(&t.fields())) };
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
                if !has_calendar {
                    took.skipped += 1;
                    remember(s, account, collection, change, now, true);
                }
                continue;
            };
            let tasks = mailcraft_ical::parse(raw, offset_at).tasks;
            let parsed = tasks.len();
            fresh = keyed_tasks(&change.href, tasks);
            let written = raw.lines().filter(|l| l.trim().eq_ignore_ascii_case("BEGIN:VTODO")).count();
            whole = parsed <= MAX_PER_RESOURCE && fresh.len() == parsed && parsed >= written;
        }
        let old: Vec<(String, Id)> =
            of_resource.get(change.href.as_str()).into_iter().flatten().filter_map(|k| here.get(k).map(|i| (k.clone(), *i))).collect();
        let new_keys: HashSet<String> = fresh.iter().map(|(k, _)| k.clone()).collect();
        for (key, id) in old.iter().filter(|(k, _)| (change.gone || whole) && !new_keys.contains(k)) {
            if !is_pending(s, *id) && s.mailbox.remove_task_quietly(*id).is_ok() {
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
            if !has_calendar {
                forget_seen(s, account, &change.href);
                if let Some(store) = docs.store() {
                    store.drop_one(&change.href);
                }
            }
            continue;
        }
        if !change.etag.is_empty() {
            for g in &mut s.mailbox.task_gone {
                if g.account == account && g.list == collection && resource_of(&g.id) == resource_of(&change.href) && g.etag != change.etag {
                    g.etag = change.etag.clone();
                    queue_changed = true;
                }
            }
        }
        if fresh.is_empty() {
            if !has_calendar {
                remember(s, account, collection, change, now, true);
            }
            continue;
        }
        let mut partly = false;
        for (key, mut task) in fresh {
            if gone_ids.contains(&key) {
                continue;
            }
            tidy_task(&mut task);
            task.origin = Origin { account, id: key.clone(), change_key: change.etag.clone(), ..Default::default() };
            task.list = collection.to_string();
            task.synced = Some(task.fields());
            match here.get(&key).copied() {
                Some(id) if is_pending(s, id) => {}
                Some(id) => {
                    if let Some(old) = s.mailbox.task(id).cloned() {
                        task.id = old.id;
                        task.message = old.message;
                        task.imported.clone_from(&old.imported);
                        task.local_only = old.local_only;
                        task.kept_here = old.kept_here;
                        if old != task
                            && let Ok(slot) = s.mailbox.task_mut(id)
                        {
                            *slot = task;
                            took.updated += 1;
                        }
                    }
                }
                None if s.mailbox.tasks.len() < mailcraft_model::remote_tasks::MAX_TASKS => {
                    let id = s.mailbox.add_task(task);
                    of_resource.entry(change.href.clone()).or_default().push(key.clone());
                    here.insert(key, id);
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
            for key in of_resource.get(change.href.as_str()).into_iter().flatten() {
                if let Some(id) = here.get(key)
                    && let Ok(task) = s.mailbox.task_mut(*id)
                {
                    task.origin.change_key.clear();
                }
            }
            forget_seen(s, account, &change.href);
        } else {
            remember(s, account, collection, change, now, false);
        }
        if !has_calendar && let Some(store) = docs.store() {
            store.drop_one(&change.href);
            if let Some(doc) = change.raw.as_deref() {
                store.keep(&change.href, doc, i64::MAX, &|| ends_of(s, account, offset_at));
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
            .filter(|(resource, keys)| {
                !present.contains(resource.as_str()) && !keys.is_empty() && keys.iter().all(|k| here.get(k).is_some_and(|id| !is_pending(s, *id)))
            })
            .map(|(resource, _)| resource.clone())
            .collect();
        for resource in gone {
            for key in of_resource.get(&resource).into_iter().flatten() {
                let Some(id) = here.get(key) else { continue };
                if s.mailbox.remove_task_quietly(*id).is_ok() {
                    took.removed += 1;
                    swept += 1;
                }
            }
            if !has_calendar && let Some(store) = docs.store() {
                store.drop_one(&resource);
            }
        }
        if held > 0 && swept == held {
            all = false;
        }
        if !has_calendar && let Some(read_in) = s.dav_seen.get_mut(&account) {
            read_in.retain(|href, r| r.collection != collection || present.contains(href.as_str()));
        }
        let had = s.mailbox.task_gone.len();
        s.mailbox.task_gone.retain(|g| !(g.account == account && g.list == collection && !present.contains(resource_of(&g.id))));
        queue_changed |= s.mailbox.task_gone.len() != had;
    }
    ReadIn { changed: queue_changed || (took.added, took.updated, took.removed) != before, all }
}

/// Takes in what one CardDAV address book's read brought.
#[allow(clippy::too_many_arguments)]
fn take_contacts_read(
    s: &mut Session,
    account: Id,
    folder: Id,
    collection: &str,
    now: i64,
    pending: &HashSet<Id>,
    read: &DavRead,
    offset_at: &dyn Fn(i64) -> i32,
    docs: &mut Docs<'_>,
    took: &mut Took,
) -> ReadIn {
    let mut here: HashMap<String, Id> = HashMap::new();
    for contact in s.mailbox.contacts.values().filter(|c| c.folder == folder && c.origin.account == account && !c.origin.id.is_empty()) {
        here.insert(contact.origin.id.clone(), contact.id);
    }
    let before = (took.added, took.updated, took.removed);
    let mut queue_changed = false;
    let mut all = read.changes.len() <= MAX_CHANGES;
    let mut named: HashSet<&str> = HashSet::new();
    for change in read.changes.iter().take(MAX_CHANGES) {
        if !within(collection, &change.href) {
            took.skipped += 1;
            continue;
        }
        named.insert(change.href.as_str());
        if change.gone {
            let had = s.mailbox.contact_changes.len();
            s.mailbox.contact_changes.retain(|c| {
                !(c.account == account
                    && c.kind == ContactChangeKind::Delete
                    && c.folder == folder
                    && resource_of(&c.remote) == resource_of(&change.href))
            });
            queue_changed |= s.mailbox.contact_changes.len() != had;
            if let Some(id) = here.get(&change.href).copied()
                && !pending.contains(&id)
                && s.mailbox.remove_contact(id).is_ok()
            {
                here.remove(&change.href);
                took.removed += 1;
            }
            forget_seen(s, account, &change.href);
            if let Some(store) = docs.store() {
                store.drop_one(&change.href);
            }
            continue;
        }
        let raw = change.raw.as_deref().filter(|r| r.len() <= MAX_READ && change.etag.len() <= MAX_KEY);
        let Some(raw) = raw.filter(|r| whole_vcard(r)) else {
            took.skipped += 1;
            remember(s, account, collection, change, now, true);
            continue;
        };
        let Some(mut contact) = mailcraft_vcard::parse(raw).into_iter().next() else {
            took.skipped += 1;
            remember(s, account, collection, change, now, true);
            if let Some(store) = docs.store() {
                store.drop_one(&change.href);
            }
            continue;
        };
        contact.folder = folder;
        contact.origin = Origin { account, id: change.href.clone(), change_key: change.etag.clone(), ..Default::default() };
        match here.get(&change.href).copied() {
            Some(id) if pending.contains(&id) => {}
            Some(id) => {
                if let Some(old) = s.mailbox.contact(id).cloned() {
                    contact.id = old.id;
                    contact.favorite = old.favorite;
                    contact.imported.clone_from(&old.imported);
                    contact.imported_from.clone_from(&old.imported_from);
                    contact.moved_from = old.moved_from;
                    contact.by_agent = old.by_agent;
                    if contact.uid.is_empty() {
                        contact.uid.clone_from(&old.uid);
                    }
                    if contact.keys.is_empty() {
                        contact.keys.clone_from(&old.keys);
                    }
                    if contact.categories.is_empty() {
                        contact.categories.clone_from(&old.categories);
                    }
                    if old != contact
                        && let Ok(slot) = s.mailbox.contact_mut(id)
                    {
                        *slot = contact;
                        took.updated += 1;
                    }
                }
            }
            None if s.mailbox.contact_changes.iter().any(|c| {
                c.account == account
                    && c.kind == ContactChangeKind::Delete
                    && c.folder == folder
                    && resource_of(&c.remote) == resource_of(&change.href)
            }) =>
            {
                if !change.etag.is_empty() {
                    for ch in &mut s.mailbox.contact_changes {
                        if ch.account == account
                            && ch.kind == ContactChangeKind::Delete
                            && ch.folder == folder
                            && resource_of(&ch.remote) == resource_of(&change.href)
                            && let Some(base) = ch.base.as_mut()
                            && base.origin.change_key != change.etag
                        {
                            base.origin.change_key = change.etag.clone();
                            queue_changed = true;
                        }
                    }
                }
                continue;
            }
            None if s.mailbox.contacts.len() < MAX_CONTACTS => {
                let id = s.mailbox.add_contact(contact);
                here.insert(change.href.clone(), id);
                took.added += 1;
            }
            None => {
                took.skipped += 1;
                took.full = true;
                all = false;
                forget_seen(s, account, &change.href);
                continue;
            }
        }
        remember(s, account, collection, change, now, false);
        if let Some(store) = docs.store() {
            store.drop_one(&change.href);
            store.keep(&change.href, raw, i64::MAX, &|| ends_of(s, account, offset_at));
        }
    }
    if read.members.as_ref().is_some_and(|m| m.len() > MAX_RESOURCES) {
        all = false;
    }
    if let Some(members) = read.members.as_ref().filter(|m| m.len() <= MAX_RESOURCES) {
        let present: HashSet<&str> = members.iter().map(String::as_str).chain(named.iter().copied()).collect();
        let held = here.len();
        let mut swept = 0usize;
        let gone: Vec<(String, Id)> = here
            .iter()
            .filter(|(href, id)| !present.contains(href.as_str()) && !pending.contains(id))
            .map(|(href, id)| (href.clone(), *id))
            .collect();
        for (href, id) in gone {
            if s.mailbox.remove_contact(id).is_ok() {
                took.removed += 1;
                swept += 1;
            }
            if let Some(store) = docs.store() {
                store.drop_one(&href);
            }
        }
        if held > 0 && swept == held {
            all = false;
        }
        if let Some(read_in) = s.dav_seen.get_mut(&account) {
            read_in.retain(|href, r| r.collection != collection || present.contains(href.as_str()));
        }
        let had = s.mailbox.contact_changes.len();
        s.mailbox.contact_changes.retain(|c| {
            !(c.account == account && c.kind == ContactChangeKind::Delete && c.folder == folder && !present.contains(resource_of(&c.remote)))
        });
        queue_changed |= s.mailbox.contact_changes.len() != had;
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
    for c in s.mailbox.contacts.values().filter(|c| c.origin.account == account && !c.origin.id.is_empty()) {
        ends.insert(raw::name_of(resource_of(&c.origin.id)), i64::MAX);
    }
    for t in s.mailbox.tasks.values().filter(|t| t.origin.account == account && !t.origin.id.is_empty()) {
        ends.insert(raw::name_of(resource_of(&t.origin.id)), i64::MAX);
    }
    ends
}

/// Lets go of the documents no event, contact or task names any more.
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
                .contacts
                .values()
                .filter(|c| c.origin.account == account && !c.origin.id.is_empty())
                .map(|c| resource_of(&c.origin.id).to_string()),
        )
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

fn keyed_tasks(href: &str, tasks: Vec<Task>) -> Vec<(String, Task)> {
    let mut out: Vec<(String, Task)> = Vec::new();
    let mut keys: HashSet<String> = HashSet::new();
    for (n, task) in tasks.into_iter().take(MAX_PER_RESOURCE).enumerate() {
        let key = if n == 0 { href.to_string() } else { format!("{href}#{}", if task.uid.is_empty() { n.to_string() } else { task.uid.clone() }) };
        if key.len() <= MAX_KEY && keys.insert(key.clone()) {
            out.push((key, task));
        }
    }
    out
}

fn tidy_task(task: &mut Task) {
    let line = |text: &str| mailcraft_names::incoming(text, MAX_LINE).unwrap_or_default();
    let plain =
        |text: &str, max: usize| -> String { text.chars().filter(|c| !c.is_control() && !mailcraft_names::is_format(*c)).take(max).collect() };
    task.title = line(&task.title);
    task.notes =
        task.notes.chars().filter(|c| matches!(c, '\n' | '\t') || !(c.is_control() || mailcraft_names::is_format(*c))).take(MAX_NOTE).collect();
    task.uid = plain(&task.uid, MAX_KEY);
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
