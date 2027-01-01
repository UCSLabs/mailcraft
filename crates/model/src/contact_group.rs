// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Contact groups (#3687): people written to together, kept in [`crate::Mailbox::contact_groups`]
//! on this computer. A group is no [`crate::Contact`]: nothing of it goes to a contacts server.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::{Address, Id, Mailbox};

/// Most contact groups a mailbox keeps.
pub const MAX_CONTACT_GROUPS: usize = 500;
/// Most members of one group, as many as are read of a .pst file's distribution list.
pub const MAX_GROUP_MEMBERS: usize = 1000;
/// Longest address of a member, in characters.
const MAX_MEMBER_EMAIL: usize = 320;

/// Somebody in a contact group.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct GroupMember {
    /// The contact it is, or 0 for an address alone. It may name one that is gone: the address
    /// below stands then.
    #[serde(skip_serializing_if = "crate::is_zero_id")]
    pub contact: Id,
    /// The name and the address the member was added with.
    pub name: String,
    pub email: String,
}

/// A name for several people, to write to them together.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ContactGroup {
    pub id: Id,
    pub name: String,
    #[serde(deserialize_with = "crate::sync::lenient_list")]
    pub members: Vec<GroupMember>,
}

/// Whether a member can have this address: a whole one that mail can go to.
pub fn is_member_email(email: &str) -> bool {
    email.chars().count() <= MAX_MEMBER_EMAIL && crate::search::is_address(email) && crate::is_valid_email(email)
}

impl ContactGroup {
    /// The group as it is kept: its name and its members' cleaned, a member without a whole
    /// address left out, each address once, at most [`MAX_GROUP_MEMBERS`]. `None` without a name.
    pub fn tidy(mut self) -> Option<ContactGroup> {
        self.name = crate::clean_name(&self.name)?;
        let mut seen = HashSet::new();
        self.members.retain_mut(|m| {
            m.email = m.email.trim().to_string();
            m.name = crate::clean_name(&m.name).unwrap_or_default();
            is_member_email(&m.email) && seen.insert(crate::search::address_key(&m.email))
        });
        self.members.truncate(MAX_GROUP_MEMBERS);
        Some(self)
    }
}

impl Mailbox {
    pub fn contact_group(&self, id: Id) -> Option<&ContactGroup> {
        self.contact_groups.iter().find(|g| g.id == id)
    }

    /// The name and address a member is written to at. A contact's own count while it is here: the
    /// address the member was added with if the contact still has it, else the contact's first.
    pub fn member_address(&self, member: &GroupMember) -> Address {
        let kept = || Address { name: member.name.clone(), email: member.email.clone() };
        let Some(contact) = self.contact(member.contact) else { return kept() };
        let key = crate::search::address_key(&member.email);
        let has = contact.emails.iter().any(|e| crate::search::address_key(&e.value) == key);
        let email = if has { Some(member.email.as_str()) } else { contact.emails.iter().map(|e| e.value.trim()).find(|e| is_member_email(e)) };
        email.map_or_else(kept, |email| Address { name: contact.name(), email: email.to_string() })
    }

    /// Everybody in the group, each address once: two members can come to one, when their
    /// contacts changed.
    pub fn group_addresses(&self, group: &ContactGroup) -> Vec<Address> {
        let mut seen = HashSet::new();
        group.members.iter().map(|m| self.member_address(m)).filter(|a| seen.insert(crate::search::address_key(&a.email))).collect()
    }

    /// The contact is about to go: the groups it is in keep the name and address it is written to
    /// at now, not those it was added with.
    pub(crate) fn keep_member_addresses(&mut self, contact: Id) {
        let mut groups = std::mem::take(&mut self.contact_groups);
        for m in groups.iter_mut().flat_map(|g| &mut g.members).filter(|m| m.contact == contact) {
            let now = self.member_address(m);
            (m.name, m.email) = (now.name, now.email);
        }
        self.contact_groups = groups;
    }

    /// The contact `old` is `new` from now on (merged into it, or moved to another folder), in the
    /// groups it is in too.
    pub fn regroup_contact(&mut self, old: Id, new: Id) {
        self.contact_groups.iter_mut().flat_map(|g| &mut g.members).filter(|m| m.contact == old).for_each(|m| m.contact = new);
    }

    /// Whether anything of the groups of a file had to be put right.
    pub(crate) fn repair_contact_groups(&mut self) -> bool {
        let before = std::mem::take(&mut self.contact_groups);
        let mut ids = HashSet::new();
        self.contact_groups = before
            .iter()
            .filter(|g| (1..=crate::mailbox::MAX_ID).contains(&g.id) && ids.insert(g.id))
            .filter_map(|g| g.clone().tidy())
            .take(MAX_CONTACT_GROUPS)
            .collect();
        self.contact_groups != before
    }
}

#[cfg(test)]
#[path = "contact_group_tests.rs"]
mod contact_group_tests;
