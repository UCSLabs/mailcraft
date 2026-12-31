// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use crate::{Contact, Labeled};

fn member(contact: Id, email: &str) -> GroupMember {
    GroupMember { contact, name: "As added".into(), email: email.into() }
}

fn with_mails(mails: &[&str]) -> Contact {
    let emails = mails.iter().map(|m| Labeled { label: String::new(), value: (*m).into() }).collect();
    Contact { display_name: "Ada Now".into(), emails, ..Contact::default() }
}

#[test]
fn a_member_is_written_to_where_its_contact_is_now() {
    let mut mb = Mailbox::default();
    let ada = mb.add_contact(with_mails(&["first@example.org", "second@example.org"]));
    let at = |mb: &Mailbox, email: &str| mb.member_address(&member(ada, email));
    assert_eq!(at(&mb, "SECOND@example.org").email, "SECOND@example.org", "the address chosen, while the contact has it");
    assert_eq!(at(&mb, "old@example.org"), Address { name: "Ada Now".into(), email: "first@example.org".into() });
    mb.contact_mut(ada).unwrap().emails.clear();
    assert_eq!(at(&mb, "old@example.org").email, "old@example.org", "a contact without an address leaves the one kept");
    mb.remove_contact(ada).unwrap();
    assert_eq!(at(&mb, "old@example.org"), Address { name: "As added".into(), email: "old@example.org".into() });
}

#[test]
fn two_members_that_come_to_one_address_get_one_message() {
    let mut mb = Mailbox::default();
    let ada = mb.add_contact(with_mails(&["ada@example.org"]));
    let group = ContactGroup { id: 1, name: "G".into(), members: vec![member(ada, "old@example.org"), member(0, "Ada@example.org")] };
    assert_eq!(mb.group_addresses(&group).len(), 1);
}

#[test]
fn a_file_s_groups_are_put_right() {
    let mut mb = Mailbox::default();
    let group = |id, name: &str, members| ContactGroup { id, name: name.into(), members };
    let many = (0..MAX_GROUP_MEMBERS + 5).map(|i| member(0, &format!("p{i}@example.org"))).collect();
    mb.contact_groups = vec![
        group(
            7,
            "Team\u{0}",
            vec![member(0, " a@example.org "), member(0, "A@example.org"), member(0, "nobody"), member(900, "b@example.org\r\nBcc: x@example.org")],
        ),
        group(7, "Same id", vec![]),
        group(0, "No id", vec![]),
        group(8, " ", vec![]),
        group(9, "Many", many),
    ];
    mb.repair();
    assert_eq!(
        mb.contact_groups.iter().map(|g| (g.id, g.name.as_str(), g.members.len())).collect::<Vec<_>>(),
        [(7, "Team", 1), (9, "Many", MAX_GROUP_MEMBERS)]
    );
    assert!(mb.alloc_id() > 9);
    assert!(!mb.repair_contact_groups(), "once right, it stays as it is");
}

#[test]
fn a_mailbox_without_groups_is_written_as_before() {
    assert!(!serde_json::to_string(&Mailbox::default()).unwrap().contains("contactGroups"));
    let read: Mailbox =
        serde_json::from_str(r#"{"contactGroups": [5, {"id": 3, "name": "Kept", "members": [{"email": "a@example.org"}, 7]}]}"#).unwrap();
    assert_eq!(
        read.contact_groups,
        [ContactGroup { id: 3, name: "Kept".into(), members: vec![GroupMember { email: "a@example.org".into(), ..GroupMember::default() }] }]
    );
}
