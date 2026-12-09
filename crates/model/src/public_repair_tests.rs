// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The repair of public mirrors whose account the file numbered wrong (#1270 review).

use crate::*;

/// An account id beyond the biggest one a mailbox uses: repair gives the account a fresh one.
const OUT_OF_RANGE: Id = (1 << 53) + 7;

/// A saved Exchange account with an out-of-range id is given a fresh number — and its public
/// mirrors go with it: a stale public calendar the owner no longer has picked is removed together
/// with its events, instead of surviving for ever because the repair looked for it under the
/// number it had just abandoned (#1270 review).
#[test]
fn a_stale_public_calendar_goes_when_its_account_is_renumbered() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 40,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let event = mb.add_event(Event { calendar: 40, ..Default::default() }).unwrap();
    mb.repair();
    assert!(mb.calendar(40).is_none(), "the mirror goes even though its account was renumbered by the repair itself");
    assert!(mb.event(event).is_none(), "and its cached events with it");
}

/// A number two accounts share says whose mirrors it is for neither one: repair gives both
/// accounts fresh numbers and leaves the mirror alone, instead of handing it to whichever
/// duplicate was read last (#1270 review).
#[test]
fn a_shared_out_of_range_account_id_hands_over_no_mirrors() {
    let mut mb = Mailbox::default();
    for email in ["ada@example.org", "bob@example.org"] {
        mb.accounts.push(Account { id: OUT_OF_RANGE, email: email.into(), kind: AccountKind::Exchange, ..Default::default() });
    }
    mb.calendars.push(Calendar {
        id: 42,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.repair();
    let ids: Vec<Id> = mb.accounts.iter().map(|a| a.id).collect();
    assert!(ids.iter().all(|id| *id != 0 && *id < OUT_OF_RANGE), "both accounts left the shared number for good ones: {ids:?}");
    let kept = mb.calendar(42).expect("an ambiguous mirror is nobody's to remove");
    assert_eq!(kept.origin.account, OUT_OF_RANGE, "it keeps the number as it was saved, rather than the claim of one account");
}

/// 0 is nobody's account number — it marks data that lives on this computer. An account saved
/// under it gets a fresh number, and the mailbox's own calendars stay local: they must not be
/// handed to the account that left the number behind (#1270 review).
#[test]
fn a_local_calendar_stays_local_when_an_account_leaves_zero() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 0, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 41,
        name: "Birthdays".into(),
        origin: Origin { account: 0, id: "local-birthdays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.repair();
    let fresh = mb.accounts.first().expect("the account stands").id;
    assert!(fresh != 0 && fresh < OUT_OF_RANGE, "the account got a number of its own: {fresh}");
    assert_eq!(mb.calendar(41).expect("the local calendar stands").origin.account, 0, "and the local calendar still names this computer");
}

/// The contacts of a book that moves with its renumbered account name that account in their
/// origin too, as the book does (#1365 review).
#[test]
fn contacts_in_a_moved_book_follow_its_account() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.contact_folders.push(ContactFolder {
        id: 50,
        account: OUT_OF_RANGE,
        remote: "books/oneself".into(),
        owner: FolderOwner::Own,
        ..Default::default()
    });
    let contact = mb.add_contact(Contact {
        folder: 50,
        origin: Origin { account: OUT_OF_RANGE, id: "c-1".into(), ..Default::default() },
        ..Default::default()
    });
    mb.repair();
    let fresh = mb.accounts.first().expect("the account stands").id;
    assert!(fresh != OUT_OF_RANGE && fresh < OUT_OF_RANGE, "the account got a fresh number: {fresh}");
    assert_eq!(mb.contact_folders.iter().find(|f| f.id == 50).expect("the book stands").account, fresh, "the book went with it");
    assert_eq!(mb.contact(contact).expect("the contact stands").origin.account, fresh, "and the contact names the account its book now names");
}
