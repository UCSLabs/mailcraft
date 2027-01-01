// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! People › Contact groups (#3687): a name for several people, kept on this computer.

use mailcraft_model::{Address, ContactGroup, GroupMember, MAX_CONTACT_GROUPS, MAX_GROUP_MEMBERS, is_member_email, search};
use serde_json::{Value, json};

use super::{bad, fail};
use crate::{CmdError, CmdResult, CommandSpec, Session, p};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("people.newGroup", "New Contact Group", "Home › New", new)
            .params(r#"{"name": string, "members"?: [number (a contact's id) | {"contact": number, "email"?: string (which of its addresses; default: its first)} | string ("Ada <ada@example.org>")]} — the group is kept on this computer, each address once; a member that is no contact or no whole address is refused, and so is the name of another group"#),
        CommandSpec::new("people.editGroup", "Edit Contact Group", "People", edit)
            .params(r#"{"id": number, "name"?: string, "members"?: [as people.newGroup] (all of them afterwards)}"#),
        CommandSpec::new("people.deleteGroup", "Delete Contact Group", "People", delete)
            .params(r#"{"id": number} — the group only: its members' contacts stay"#),
        CommandSpec::new("people.groups", "Contact Groups", "People", groups)
            .reads()
            .params("{} — every contact group by name, with its members as they are written to now; `contact` is 0 for an address alone"),
    ]
}

fn member(s: &Session, v: &Value) -> Result<GroupMember, CmdError> {
    if let Some(text) = v.as_str() {
        let who = Address::parse(text).filter(|a| is_member_email(&a.email)).ok_or_else(|| bad("a member is a contact or a whole address"))?;
        return Ok(GroupMember { contact: 0, name: who.name, email: who.email });
    }
    let named = if v.is_object() { v.clone() } else { json!({"contact": v}) };
    let id = p::id_strict(&named, "contact")?.ok_or_else(|| bad("a member is a contact or a whole address"))?;
    let contact = s.mailbox.contact(id).ok_or_else(|| failed!("no contact with id {id}", id))?;
    let mut addresses = contact.emails.iter().map(|e| e.value.trim()).filter(|e| is_member_email(e));
    let email = match named.get("email") {
        Some(_) => {
            let key = search::address_key(p::req_str(&named, "email")?);
            addresses.find(|e| search::address_key(e) == key).ok_or_else(|| fail("the contact doesn't have that address"))?
        }
        None => addresses.next().ok_or_else(|| fail("this contact has no e-mail address"))?,
    };
    Ok(GroupMember { contact: id, name: contact.name(), email: email.to_string() })
}

/// The members `v` names; `None` when it names none at all (an edit leaves them then).
fn members(s: &Session, v: &Value) -> Result<Option<Vec<GroupMember>>, CmdError> {
    let Some(list) = v.get("members") else { return Ok(None) };
    let list = list.as_array().ok_or_else(|| bad("`members` is a list"))?;
    if list.len() > MAX_GROUP_MEMBERS {
        return Err(fail("a contact group holds at most 1,000 members"));
    }
    list.iter().map(|m| member(s, m)).collect::<Result<Vec<_>, _>>().map(Some)
}

/// Who an edit would leave in the group, for the question to the owner; `None` when it doesn't
/// change them.
pub(crate) fn members_said(s: &Session, v: &Value) -> Option<Vec<String>> {
    members(s, v).ok().flatten().map(|m| m.into_iter().map(|m| m.email).collect())
}

/// The group as it is kept; one name is one group's.
fn tidy(s: &Session, group: ContactGroup) -> Result<ContactGroup, CmdError> {
    let group = group.tidy().ok_or_else(|| bad("a contact group needs a name"))?;
    let name = group.name.to_lowercase();
    if s.mailbox.contact_groups.iter().any(|g| g.id != group.id && g.name.to_lowercase() == name) {
        return Err(failed!("there is already a contact group named \"{name}\"", name = group.name));
    }
    Ok(group)
}

fn new(s: &mut Session, v: &Value) -> CmdResult {
    let mut group = tidy(s, ContactGroup { id: 0, name: p::req_str(v, "name")?.to_string(), members: members(s, v)?.unwrap_or_default() })?;
    if s.mailbox.contact_groups.len() >= MAX_CONTACT_GROUPS {
        return Err(fail("there are already 500 contact groups"));
    }
    group.id = s.mailbox.alloc_id();
    let (id, count) = (group.id, group.members.len());
    s.mailbox.contact_groups.push(group);
    Ok(json!({"id": id, "members": count}))
}

fn at(s: &Session, v: &Value) -> Result<usize, CmdError> {
    let id = p::id_strict(v, "id")?.ok_or_else(|| bad("`id` (number) is required"))?;
    s.mailbox.contact_groups.iter().position(|g| g.id == id).ok_or_else(|| failed!("no contact group with id {id}", id))
}

fn edit(s: &mut Session, v: &Value) -> CmdResult {
    let at = at(s, v)?;
    let mut group = s.mailbox.contact_groups.get(at).cloned().ok_or_else(|| fail("the contact group is gone"))?;
    if v.get("name").is_some() {
        group.name = p::req_str(v, "name")?.to_string();
    }
    if let Some(list) = members(s, v)? {
        group.members = list;
    }
    let group = tidy(s, group)?;
    let (id, count) = (group.id, group.members.len());
    if let Some(kept) = s.mailbox.contact_groups.get_mut(at) {
        *kept = group;
    }
    Ok(json!({"id": id, "members": count}))
}

fn delete(s: &mut Session, v: &Value) -> CmdResult {
    let at = at(s, v)?;
    let gone = s.mailbox.contact_groups.remove(at);
    Ok(json!({"deleted": gone.id}))
}

/// The contact groups by name.
pub fn sorted(s: &Session) -> Vec<&ContactGroup> {
    let mut list: Vec<&ContactGroup> = s.mailbox.contact_groups.iter().collect();
    list.sort_by_cached_key(|g| (g.name.to_lowercase(), g.id));
    list
}

/// The groups whose name `query` could be the start of, as [`super::compose::suggest`] compares a
/// person's, by name and at most `limit`, each with everybody it writes to. One that writes to
/// nobody is left out.
pub fn suggest(s: &Session, query: &str, limit: usize) -> Vec<(String, Vec<Address>)> {
    let Some(typed) = super::compose::Typed::new(query) else { return Vec::new() };
    let fits = sorted(s).into_iter().filter(|g| typed.fits(&g.name, ""));
    fits.map(|g| (g.name.clone(), s.mailbox.group_addresses(g))).filter(|(_, who)| !who.is_empty()).take(limit).collect()
}

/// Everybody in the group with exactly this name, in any letter case; `None` when no group that
/// writes to anybody has it. Empty when another could be meant: a second group (of a file), or a
/// contact with an address.
pub fn named(s: &Session, name: &str) -> Option<Vec<Address>> {
    let name = name.trim().to_lowercase();
    let mut groups =
        s.mailbox.contact_groups.iter().filter(|g| g.name.to_lowercase() == name).map(|g| s.mailbox.group_addresses(g)).filter(|who| !who.is_empty());
    let group = groups.next()?;
    let other = groups.next().is_some() || s.mailbox.contacts.values().any(|c| c.address().is_some() && c.name().trim().to_lowercase() == name);
    Some(if other { Vec::new() } else { group })
}

/// The groups [`named`] could mean, for the owner to choose one: `contactGroup` is its id, and
/// `members` how many it writes to.
pub(super) fn choices(s: &Session, name: &str) -> Vec<Value> {
    let name = name.trim().to_lowercase();
    let same = sorted(s).into_iter().filter(|g| g.name.to_lowercase() == name);
    let count = same.map(|g| (g, s.mailbox.group_addresses(g).len())).filter(|(_, n)| *n > 0);
    count.map(|(g, n)| json!({"contactGroup": g.id, "name": g.name, "members": n, "from": "groups"})).collect()
}

fn groups(s: &mut Session, _: &Value) -> CmdResult {
    let row = |m: &GroupMember| {
        let now = s.mailbox.member_address(m);
        json!({"contact": if s.mailbox.contact(m.contact).is_some() { m.contact } else { 0 }, "name": now.name, "email": now.email})
    };
    let list: Vec<Value> =
        sorted(s).into_iter().map(|g| json!({"id": g.id, "name": g.name, "members": g.members.iter().map(row).collect::<Vec<_>>()})).collect();
    Ok(json!({"groups": list}))
}

#[cfg(test)]
#[path = "people_groups_tests.rs"]
mod people_groups_tests;
