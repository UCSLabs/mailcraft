// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #1660: the Sent Items of a mailbox shared with the account is a folder others can put mail into,
//! so what lies there is neither the owner's own mail nor a sign of whom the owner wrote to.
//! Invented people.

use mailcraft_model::{Account, AccountKind, Address, Mailbox, Message, SenderAddress, SenderKind, SharedPlace};

use super::*;

const TEAM: &str = "team@company.example";

/// Grace, who may send as the team's address: the session, her Sent Items and the team's.
fn session() -> (Session, Id, Id) {
    let mut mb = Mailbox::default();
    let team = SenderAddress { email: TEAM.into(), kind: SenderKind::SendAs, ..Default::default() };
    let grace = Account { email: "grace@company.example".into(), kind: AccountKind::Imap, sender_addresses: vec![team], ..Default::default() };
    let account = mb.add_account(grace);
    let own = mb.folder_of_kind(account, FolderKind::Sent).unwrap();
    let shared = mb.add_folder(account, None, "Sent of the team").unwrap();
    let f = mb.folder_mut(shared).unwrap();
    (f.remote, f.theirs) = ("Shared/team/Sent".into(), Some(true));
    f.shared_place = Some(SharedPlace { owner: TEAM.into(), job: FolderKind::Sent });
    assert!(mb.files_sent_mail(mb.folder(shared).unwrap()));
    (Session::at(mb, 1_791_993_600, 0), own, shared)
}

fn put(s: &mut Session, folder: Id, from: &str) -> Message {
    let account = s.mailbox.accounts[0].id;
    let mut m =
        Message { account, folder, from: Address::new("Sales", from), to: vec![Address::new("Kit", "kit@partner.example")], ..Default::default() };
    m.body.html = Some("<p><a href=\"https://elsewhere.example/in\">https://bank.example</a></p>".into());
    let id = s.mailbox.add_message(m).unwrap();
    s.mailbox_changed();
    s.mailbox.message(id).unwrap().clone()
}

#[test]
fn mail_in_a_shared_sent_items_is_checked_as_anywhere_unless_it_is_the_owners() {
    let (mut s, own, shared) = session();
    for from in ["mallory@elsewhere.example", TEAM] {
        let m = put(&mut s, shared, from);
        let warnings = s.sender_warnings(&m, true);
        assert!(warnings.iter().any(|w| matches!(w, Warning::LinkMismatch { .. })), "{from}: {warnings:?}");
        assert_eq!(warnings.iter().any(|w| matches!(w, Warning::External { .. })), from != TEAM, "{from}: {warnings:?}");
    }
    let mine = put(&mut s, shared, "grace@company.example");
    assert_eq!(*s.sender_warnings(&mine, true), [], "the owner's own address");
    let mine = put(&mut s, own, TEAM);
    assert_eq!(*s.sender_warnings(&mine, true), [], "the owner's own Sent Items");
}

#[test]
fn whom_a_colleague_wrote_to_isnt_someone_the_owner_wrote_to() {
    let (mut s, own, shared) = session();
    put(&mut s, shared, TEAM);
    let mut known = Known::default();
    known.update(&s);
    assert!(known.written_to.is_empty());
    put(&mut s, own, TEAM);
    known.update(&s);
    assert_eq!(known.written_to.len(), 1);
}
