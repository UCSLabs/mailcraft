// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The repair of public mirrors whose account the file numbered wrong (#1270 review).

use crate::*;

/// An account id beyond the biggest one a mailbox uses: repair gives the account a fresh one.
const OUT_OF_RANGE: Id = (1 << 53) + 7;

/// A second id beyond range: a calendar's own number, damaged next to the account's.
const ALSO_OUT_OF_RANGE: Id = (1 << 53) + 21;

/// A legal id right at the range the file may hold: it makes the number repair hands out next
/// the first one beyond range.
const AT_RANGE: Id = 1 << 53;

/// The first id beyond range: the number repair hands out when a legal one stands at
/// `AT_RANGE` — and one another calendar may still be holding.
const JUST_BEYOND: Id = (1 << 53) + 1;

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
    let event = mb
        .add_event(Event { calendar: 40, origin: Origin { account: OUT_OF_RANGE, id: "e-1".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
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

/// A book saved under 0 — the number of the folder that holds the contacts kept on this
/// computer — hands over nothing: local contacts stay local when a damaged account leaves the
/// number behind (#1270 review).
#[test]
fn a_local_contact_stays_when_an_idless_book_moves() {
    use crate::contact_sync::ContactFolder;
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: 0, account: OUT_OF_RANGE, ..Default::default() });
    let contact = mb.add_contact(Contact::default());
    mb.repair();
    let c = mb.contact(contact).expect("the contact stands");
    assert_eq!((c.folder, c.origin.account), (0, 0), "contacts on this computer stay on this computer");
}

/// Two books saved under one number: which one survives is the folder repair's to decide, and
/// the contacts of the other account's book must not be rewritten to the account the
/// renumbering account just got (#1365 review).
#[test]
fn a_shared_book_id_rewrites_no_contacts() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: 50, account: 1, remote: "books/ada".into(), owner: FolderOwner::Own, ..Default::default() });
    mb.contact_folders.push(ContactFolder {
        id: 50,
        account: OUT_OF_RANGE,
        remote: "books/bob".into(),
        owner: FolderOwner::Own,
        ..Default::default()
    });
    let contact =
        mb.add_contact(Contact { folder: 50, origin: Origin { account: 1, id: "c-ada".into(), ..Default::default() }, ..Default::default() });
    // (And one that names Bob's account under its damaged number: the shared book id is what
    // stops the remap — without it the contact would be handed Bob's new number.)
    let bobs = mb.add_contact(Contact {
        folder: 50,
        origin: Origin { account: OUT_OF_RANGE, id: "c-bob".into(), ..Default::default() },
        ..Default::default()
    });
    mb.repair();
    let c = mb.contact(contact).expect("the contact stands");
    assert_eq!((c.folder, c.origin.account), (50, 1), "Ada's contact stays in Ada's book, whatever number Bob's account got");
    let new_bob = mb.accounts.iter().find(|a| a.email == "bob@example.org").map(|a| a.id).expect("Bob's account stands");
    assert_ne!(new_bob, OUT_OF_RANGE, "Bob's account was renumbered");
    let b = mb.contact(bobs).expect("Bob's contact stands");
    assert_ne!(b.origin.account, new_bob, "a contact of a shared book id is not remapped to the account's new number");
}

/// A picked public calendar follows its renumbered account, and its cached events follow the
/// calendar: the merge looks events up by the account they name, and an event left under the
/// abandoned number would come back as a second copy and never leave (#1270 review).
#[test]
fn cached_events_follow_their_moved_calendar() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut account = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Public Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(account);
    mb.calendars.push(Calendar {
        id: 44,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let event = mb
        .add_event(Event { calendar: 44, origin: Origin { account: OUT_OF_RANGE, id: "e-1".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    mb.repair();
    let fresh = mb.accounts.first().expect("the account stands").id;
    assert_eq!(mb.calendar(44).expect("the picked mirror stands").origin.account, fresh, "the mirror follows its account");
    assert_eq!(mb.event(event).expect("the cached event stands").origin.account, fresh, "and the event names the number its calendar now names");
}

/// Two accounts saved under the number just beyond the biggest one the mailbox uses: the
/// repair's fresh numbers skip the disputed one — handing it to the first account would leave
/// the second's mirrors as unplaceable as they were (#1270 review).
#[test]
fn ambiguous_numbers_are_skipped_when_the_repair_hands_out_numbers() {
    const TOP: Id = 1 << 53;
    const DISPUTED: Id = TOP + 1;
    let mut mb = Mailbox::default();
    mb.folders.push(Folder { id: TOP, ..Default::default() });
    for email in ["ada@example.org", "bob@example.org"] {
        mb.accounts.push(Account { id: DISPUTED, email: email.into(), kind: AccountKind::Exchange, ..Default::default() });
    }
    mb.repair();
    let ids: Vec<Id> = mb.accounts.iter().map(|a| a.id).collect();
    assert!(ids.iter().all(|id| *id != DISPUTED), "the repair hands out numbers nobody disputes: {ids:?}");
    assert_ne!(ids[0], ids[1], "and no number twice");
}

/// Two accounts saved under one number outside the valid range, and two unpicked public
/// calendars under that number sharing a calendar id: the renumbering remaps neither calendar,
/// so the purge must leave their cached events alone too — deleting them would empty two
/// calendars that both stand, and the orphaned ones go to a calendar of the mailbox's own
/// rather than onto one of the mirrors (#1365 review).
#[test]
fn events_under_an_ambiguous_account_id_are_not_deleted() {
    let mut mb = Mailbox::default();
    for email in ["ada@example.org", "bob@example.org"] {
        mb.accounts.push(Account { id: OUT_OF_RANGE, email: email.into(), kind: AccountKind::Exchange, ..Default::default() });
    }
    for remote in ["pf-holidays", "pf-birthdays"] {
        mb.calendars.push(Calendar {
            id: OUT_OF_RANGE,
            name: "Public".into(),
            group: PUBLIC_GROUP.into(),
            origin: Origin { account: OUT_OF_RANGE, id: remote.into(), ..Default::default() },
            ..Default::default()
        });
    }
    let one = mb
        .add_event(Event {
            calendar: OUT_OF_RANGE,
            origin: Origin { account: OUT_OF_RANGE, id: "e-1".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    let two = mb
        .add_event(Event {
            calendar: OUT_OF_RANGE,
            origin: Origin { account: OUT_OF_RANGE, id: "e-2".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    mb.repair();
    assert_eq!(
        mb.calendars.iter().filter(|c| c.group == PUBLIC_GROUP).count(),
        2,
        "both shared mirrors stand, as an ambiguous mirror is nobody's to remove"
    );
    assert!(mb.event(one).is_some() && mb.event(two).is_some(), "neither account's claim is strong enough to empty the shared number's events");
    assert!(
        mb.event(one).is_some_and(|e| mb.calendar(e.calendar).is_some_and(|c| c.group != PUBLIC_GROUP))
            && mb.event(two).is_some_and(|e| mb.calendar(e.calendar).is_some_and(|c| c.group != PUBLIC_GROUP)),
        "the orphaned events go to a calendar of the mailbox's own, not onto a mirror that closing the pick would take with it"
    );
}

/// One account under the out-of-range number is its only owner: its unpicked public mirrors'
/// events go as they did when ownership is clear (#1365 review — the new rule requires a unique
/// owner, it doesn't suspend the purge).
#[test]
fn events_under_a_lone_out_of_range_account_id_still_go() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    for remote in ["pf-holidays", "pf-birthdays"] {
        mb.calendars.push(Calendar {
            id: OUT_OF_RANGE,
            name: "Public".into(),
            group: PUBLIC_GROUP.into(),
            origin: Origin { account: OUT_OF_RANGE, id: remote.into(), ..Default::default() },
            ..Default::default()
        });
    }
    let event = mb
        .add_event(Event {
            calendar: OUT_OF_RANGE,
            origin: Origin { account: OUT_OF_RANGE, id: "e-1".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    mb.repair();
    assert!(mb.event(event).is_none(), "the one account that held the number holds its stale mirrors' events too");
}

/// A name edit waiting in a book whose account the repair renumbered follows the book: the
/// load keeps an edit only while its account and its book agree, so an edit left at the
/// abandoned number would be dropped unheard and the merge would put the server's name back
/// over the owner's (#1365 review).
#[test]
fn a_queued_contact_edit_follows_its_moved_book() {
    use crate::contact_sync::{ContactChange, ContactChangeKind, ContactField, ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.contact_folders.push(ContactFolder {
        id: 50,
        account: OUT_OF_RANGE,
        remote: "books/oneself".into(),
        owner: FolderOwner::Own,
        writable: true,
        ..Default::default()
    });
    let base = Contact { folder: 50, origin: Origin { account: OUT_OF_RANGE, id: "c-1".into(), ..Default::default() }, ..Default::default() };
    let contact = mb.add_contact(base.clone());
    mb.contact_changes.push(ContactChange {
        account: OUT_OF_RANGE,
        kind: ContactChangeKind::Change,
        contact,
        folder: 50,
        remote: "c-1".into(),
        fields: [ContactField::DisplayName].into_iter().collect(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    let fresh = mb.accounts.first().expect("the account stands").id;
    assert_ne!(fresh, OUT_OF_RANGE, "the account got a fresh number: {fresh}");
    let change = mb.contact_changes.first().expect("the edit waits on for the renamed account");
    assert_eq!((change.account, change.folder), (fresh, 50), "the edit names the account its book now names");
}

/// A public book saved under 0 — the folder of the contacts kept on this computer — goes in the
/// folder repair, but its number is nobody's mirror to clear: local contacts must survive the
/// dropped row (#1365 review).
#[test]
fn a_dropped_idless_public_book_leaves_local_contacts_alone() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut account = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(account);
    mb.contact_folders.push(ContactFolder { id: 0, account: 1, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    let local = mb.add_contact(Contact::default());
    mb.repair();
    let c = mb.contact(local).expect("the contact kept on this computer stands");
    assert_eq!(c.folder, 0, "0 is the folder of the local contacts and no dropped row may empty it");
}

/// A public book a file saved writable carries no queued edit over its account's renumbering:
/// the folder repair marks public books read-only, and an edit may not ride a book the account
/// may not write (#1365 review).
#[test]
fn a_saved_writable_public_book_carries_no_queued_edit() {
    use crate::contact_sync::{ContactChange, ContactChangeKind, ContactField, ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut account = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(account);
    mb.contact_folders.push(ContactFolder {
        id: 50,
        account: OUT_OF_RANGE,
        remote: "pf-book".into(),
        owner: FolderOwner::Public,
        writable: true,
        ..Default::default()
    });
    let base = Contact { folder: 50, origin: Origin { account: OUT_OF_RANGE, id: "c-1".into(), ..Default::default() }, ..Default::default() };
    let contact = mb.add_contact(base.clone());
    mb.contact_changes.push(ContactChange {
        account: OUT_OF_RANGE,
        kind: ContactChangeKind::Change,
        contact,
        folder: 50,
        remote: "c-1".into(),
        fields: [ContactField::DisplayName].into_iter().collect(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.contact(contact).is_some(), "the mirror's contact stands");
    assert!(mb.contact_changes.is_empty(), "an edit waiting in a read-only book is no edit to send, renumbered account or not");
}

/// A picked public book the folder repair drops for a damaged id takes its mirror contacts
/// with it: kept on, they would sit as local copies that a refresh brings a second time and
/// closing the book can't clear; gone with the book, the next refresh rebuilds the mirror
/// (#1365 review).
#[test]
fn a_public_book_dropped_for_its_id_takes_its_mirror_contacts() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut account = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(account);
    mb.contact_folders.push(ContactFolder {
        id: OUT_OF_RANGE,
        account: 1,
        remote: "pf-book".into(),
        owner: FolderOwner::Public,
        ..Default::default()
    });
    let contact =
        mb.add_contact(Contact { folder: OUT_OF_RANGE, origin: Origin { account: 1, id: "p-1".into(), ..Default::default() }, ..Default::default() });
    mb.repair();
    assert!(mb.contact(contact).is_none(), "the mirror's contacts go with the mirror, not to On this computer");
}

/// A dropped public mirror that shares its damaged id with a dropped ordinary book: the id
/// proves nothing about which book a contact stood in, so its contacts stand and the fallback
/// keeps them on this computer — deleting them could empty an ordinary book (#1270 review).
#[test]
fn a_dropped_id_shared_with_an_ordinary_book_lets_its_contacts_stand() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut account = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(account);
    mb.contact_folders.push(ContactFolder {
        id: OUT_OF_RANGE,
        account: 1,
        remote: "pf-book".into(),
        owner: FolderOwner::Public,
        ..Default::default()
    });
    mb.contact_folders.push(ContactFolder { id: OUT_OF_RANGE, account: 1, remote: String::new(), owner: FolderOwner::Own, ..Default::default() });
    let contact =
        mb.add_contact(Contact { folder: OUT_OF_RANGE, origin: Origin { account: 1, id: "p-1".into(), ..Default::default() }, ..Default::default() });
    mb.repair();
    let kept = mb.contact(contact).cloned().unwrap();
    assert_eq!(kept.folder, 0, "an id two dropped rows share names no mirror: the contact is kept on this computer");
}

/// The dropped public book shares its number with another account's book that stands: the
/// standing book is Bob's own, so it can hold Bob's contacts — Ada's cached mirror rows are not
/// its residents and go with their book, while a contact that names no account stays as long as
/// any book stands under the number (#1270 round 19).
#[test]
fn a_dropped_public_book_loses_its_rows_even_when_another_accounts_book_keeps_the_number() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: 2, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (Bob's own book first: it keeps number 60, and Ada's mirror of the same number is dropped.)
    mb.contact_folders.push(ContactFolder { id: 60, account: 2, remote: "books/bob".into(), owner: FolderOwner::Own, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: 60, account: 1, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    let bobs = mb.add_contact(Contact { folder: 60, origin: Origin { account: 2, id: "b-1".into(), ..Default::default() }, ..Default::default() });
    let adas = mb.add_contact(Contact { folder: 60, origin: Origin { account: 1, id: "p-1".into(), ..Default::default() }, ..Default::default() });
    let ownerless = mb.add_contact(Contact { folder: 60, ..Default::default() });
    mb.repair();
    assert!(mb.contact(adas).is_none(), "Ada's cached mirror row goes with Ada's dropped book, not into Bob's");
    let kept = mb.contact(bobs).cloned().expect("Bob's own contact stands");
    assert_eq!((kept.folder, kept.origin.account), (60, 2), "in Bob's book, which kept the number");
    assert_eq!(mb.contact(ownerless).map(|c| c.folder), Some(60), "an ownerless contact stays while any book stands under the number");
}

/// A contact saved under a stale public book that names neither an account nor a server item is
/// the mailbox's own work on a damaged folder link, not one of the mirror's rows: the repair
/// keeps it and the lost-folder pass re-homes it on this computer, as the calendar purge keeps
/// such appointments for their orphan pass (#1270 review round 40).
#[test]
fn a_nameless_contact_of_a_stale_public_book_is_rehomed_not_removed() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    let account = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    // (The pick is gone from the account: the book under it is stale.)
    mb.accounts.push(account);
    mb.contact_folders.push(ContactFolder { id: 55, account: 1, remote: "pf-gone".into(), owner: FolderOwner::Public, ..Default::default() });
    let contact = mb.add_contact(Contact { folder: 55, ..Default::default() });
    let waiting = mb.add_contact(Contact { folder: 55, origin: Origin { account: 1, ..Default::default() }, ..Default::default() });
    mb.repair();
    assert_eq!(mb.contact(waiting).map(|c| (c.folder, c.origin.account)), Some((0, 0)), "nor one that waited to go up");
    let kept = mb.contact(contact).cloned().expect("the nameless contact stands");
    assert_eq!(kept.folder, 0, "kept on this computer, not deleted with the stale book");
    assert!(kept.origin.id.is_empty() && kept.origin.account == 0, "and it stayed nameless: {:?}", kept.origin);
}

/// The same for the picked mirror the folder repair drops for a damaged id: a contact that names
/// no account and no server item is not one of the mirror's rows — it stands and the lost-folder
/// pass re-homes it, while the mirror's identified rows still go with it (the test above)
/// (#1270 review round 40).
#[test]
fn a_nameless_contact_of_a_dropped_picked_book_is_rehomed_not_removed() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut account = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(account);
    mb.contact_folders.push(ContactFolder {
        id: OUT_OF_RANGE,
        account: 1,
        remote: "pf-book".into(),
        owner: FolderOwner::Public,
        ..Default::default()
    });
    let identified =
        mb.add_contact(Contact { folder: OUT_OF_RANGE, origin: Origin { account: 1, id: "p-1".into(), ..Default::default() }, ..Default::default() });
    let nameless = mb.add_contact(Contact { folder: OUT_OF_RANGE, ..Default::default() });
    let waiting = mb.add_contact(Contact { folder: OUT_OF_RANGE, origin: Origin { account: 1, ..Default::default() }, ..Default::default() });
    mb.repair();
    assert_eq!(mb.contact(waiting).map(|c| (c.folder, c.origin.account)), Some((0, 0)), "nor one that waited to go up");
    assert!(mb.contact(identified).is_none(), "the mirror's own row still goes with the mirror");
    let kept = mb.contact(nameless).cloned().expect("the nameless contact stands");
    assert_eq!(kept.folder, 0, "kept on this computer, not deleted with the mirror");
}

/// A contact in a public book that names the number the repair would have given the book's account
/// was another's: the account gets no number the file names, so the contact is never read as the
/// book's own. It keeps naming an account that isn't here, which keeps it on this computer when the
/// book is closed. The book's own contacts follow their account (CodeRabbit on #3243).
#[test]
fn a_contact_that_names_an_accounts_new_number_by_chance_leaves_its_public_book() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let damaged = |stranger: Id, owner: FolderOwner| {
        let mut mb = Mailbox::default();
        let mut account = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
        account.opened_public.push(PublicFolder { id: "book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
        mb.accounts.push(account);
        mb.contact_folders.push(ContactFolder { id: 50, account: OUT_OF_RANGE, remote: "book".into(), owner, ..Default::default() });
        let named =
            |account: Id, id: &str| Contact { folder: 50, origin: Origin { account, id: id.into(), ..Default::default() }, ..Default::default() };
        let (own, strangers) = (mb.add_contact(named(OUT_OF_RANGE, "c-own")), mb.add_contact(named(stranger, "c-other")));
        mb.repair();
        let number = mb.accounts.first().expect("the account stands").id;
        (mb, number, own, strangers)
    };
    // (The number the repair gives out doesn't depend on whom the contact names.)
    let (_, number, ..) = damaged(7_000, FolderOwner::Public);
    for owner in [FolderOwner::Public, FolderOwner::Own] {
        let (mut mb, now, own, strangers) = damaged(number, owner.clone());
        assert!(now > number, "no account gets a number the file names");
        for load in ["repaired", "loaded again"] {
            let at = |id: Id| mb.contact(id).map(|c| (c.folder, c.origin.account));
            assert_eq!(at(own), Some((50, now)), "the book's own contact, {load}: {owner:?}");
            assert_eq!(at(strangers), Some((50, number)), "the other one, {load}: {owner:?}");
            mb.repair();
        }
    }
}

/// A calendar the file saved as a mirror of a still-shown public folder is read from the load:
/// a file that saved no rights must not let it edit until a download says otherwise. A calendar
/// of another account kind that only shares the group name keeps its saved rights (#1270
/// review).
#[test]
fn a_saved_public_mirror_loads_read_while_a_same_named_other_calendar_stays() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut account = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Public Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(account);
    mb.accounts.push(Account { id: 2, email: "bob@example.org".into(), kind: AccountKind::Imap, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 10,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 1, id: "pf-holidays".into(), ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 11,
        name: "Server group".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 2, id: "g-1".into(), ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    mb.repair();
    assert_eq!(mb.calendar(10).map(|c| c.rights), Some(Rights::Read), "the mirror reads until the server says more");
    assert_eq!(mb.calendar(11).map(|c| c.rights), Some(Rights::Edit), "a calendar of another kind is nobody's mirror");
}

/// Two calendars share a valid number and both carry the `Public Folders` group name — the
/// other server may call its own group that. The ordinary row keeps the number even though the
/// Exchange mirror was saved first: an appointment the split can't settle stays under the number
/// it was saved, and only the ordinary calendar's number outlives the closing of a pick. Which
/// row is the mirror is the account-qualified question, not the group name (#1270 round 19).
#[test]
fn a_shared_number_stands_with_the_ordinary_calendar_though_the_mirror_was_saved_first() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Public Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: 2, email: "bob@example.org".into(), kind: AccountKind::Imap, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 60,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 1, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 60,
        name: "Server group".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 2, id: "g-1".into(), ..Default::default() },
        rights: Rights::Edit,
        ..Default::default()
    });
    mb.repair();
    let holder = mb.calendar(60).expect("the number stands with one of them");
    assert_eq!((holder.origin.account, holder.origin.id.as_str()), (2, "g-1"), "the ordinary calendar of the same-named group keeps the number");
    let mirror = mb.calendars.iter().find(|c| c.origin.id == "pf-holidays").expect("the mirror stands, its pick was not closed");
    assert_ne!(mirror.id, 60, "the mirror moved to a number of its own: {mirror:?}",);
}

/// Two accounts share a valid number: it stands with the first of them, and only that one's
/// picks say what is shown under the number. The second had opened a book whose mirror lies
/// under the shared number beside an unpicked one: both mirrors are stale for the number's first
/// owner, so their cached events go in the pass that still knows the shared calendar id — left
/// over, the renumbering would strand them on calendars that go next and the merge would move
/// them into the default calendar (#1365 review).
#[test]
fn events_of_mirrors_under_a_shared_valid_id_go_in_the_first_pass() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 5, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    let mut second = Account { id: 5, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    second.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Public Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(second);
    for remote in ["pf-holidays", "pf-birthdays"] {
        mb.calendars.push(Calendar {
            id: OUT_OF_RANGE,
            name: "Public".into(),
            group: PUBLIC_GROUP.into(),
            origin: Origin { account: 5, id: remote.into(), ..Default::default() },
            ..Default::default()
        });
    }
    let one = mb
        .add_event(Event { calendar: OUT_OF_RANGE, origin: Origin { account: 5, id: "e-1".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let two = mb
        .add_event(Event { calendar: OUT_OF_RANGE, origin: Origin { account: 5, id: "e-2".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    mb.repair();
    assert!(
        mb.event(one).is_none() && mb.event(two).is_none(),
        "under the shared number only the first account's picks are shown, and it picked nothing"
    );
}

/// An ordinary book the file saved read-only still holds its queued edits — writability says
/// whether they may go now, not whether they wait — so a renumbered account moves an edit with
/// the book whatever the book's saved flag says (#1365 review).
#[test]
fn a_queued_edit_in_a_read_only_book_follows_its_moved_book() {
    use crate::contact_sync::{ContactChange, ContactChangeKind, ContactField, ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.contact_folders.push(ContactFolder {
        id: 50,
        account: OUT_OF_RANGE,
        remote: "books/oneself".into(),
        owner: FolderOwner::Own,
        writable: false,
        ..Default::default()
    });
    let base = Contact { folder: 50, origin: Origin { account: OUT_OF_RANGE, id: "c-1".into(), ..Default::default() }, ..Default::default() };
    let contact = mb.add_contact(base.clone());
    mb.contact_changes.push(ContactChange {
        account: OUT_OF_RANGE,
        kind: ContactChangeKind::Change,
        contact,
        folder: 50,
        remote: "c-1".into(),
        fields: [ContactField::DisplayName].into_iter().collect(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    let fresh = mb.accounts.first().expect("the account stands").id;
    let change = mb.contact_changes.first().expect("the edit waits on for the renamed account");
    assert_eq!((change.account, change.folder), (fresh, 50), "a read-only spell doesn't send the waiting edit away");
}

/// The copy a queued deletion keeps for its give-up names its account too: the repair moves it
/// with the book, so a give-up puts the contact back where its book now stands — one left under
/// the abandoned number would come back as a second copy the merge never clears (#1365 review).
#[test]
fn a_queued_deletion_moves_its_give_up_copy_with_the_book() {
    use crate::contact_sync::{ContactChange, ContactChangeKind, ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.contact_folders.push(ContactFolder {
        id: 50,
        account: OUT_OF_RANGE,
        remote: "books/oneself".into(),
        owner: FolderOwner::Own,
        writable: true,
        ..Default::default()
    });
    let base = Contact { folder: 50, origin: Origin { account: OUT_OF_RANGE, id: "c-1".into(), ..Default::default() }, ..Default::default() };
    // (The contact is gone from here already; only its deletion waits to be sent.)
    mb.contact_changes.push(ContactChange {
        account: OUT_OF_RANGE,
        kind: ContactChangeKind::Delete,
        contact: 90,
        folder: 50,
        remote: "c-1".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    let fresh = mb.accounts.first().expect("the account stands").id;
    let change = mb.contact_changes.first().expect("the deletion waits on for the renamed account");
    assert_eq!(change.account, fresh, "the deletion names the account its book now names");
    assert_eq!(change.base.as_ref().expect("the give-up copy").origin.account, fresh, "and so does the copy a give-up puts back");
}

/// A queued appointment edit follows the account's renumbering — the next download asks for
/// the account's pending edits by that number, and an edit left at the abandoned one would be
/// passed over and the owner's edited copy replaced by the server's — and the copy it keeps
/// for its give-up goes with it (#1365 review).
#[test]
fn a_queued_appointment_edit_follows_its_moved_account() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 45,
        name: "Work".into(),
        origin: Origin { account: OUT_OF_RANGE, id: "cal-1".into(), ..Default::default() },
        ..Default::default()
    });
    let event = mb
        .add_event(Event {
            calendar: 45,
            title: "Kickoff".into(),
            origin: Origin { account: OUT_OF_RANGE, id: "e-1".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    let base = Event { calendar: 45, origin: Origin { account: OUT_OF_RANGE, id: "e-1".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: OUT_OF_RANGE,
        kind: EventChangeKind::Update,
        event,
        remote: "e-1".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    let fresh = mb.accounts.first().expect("the account stands").id;
    let change = mb.event_changes.first().expect("the edit waits on for the renamed account");
    assert_eq!((change.account, change.event), (fresh, event), "the edit names the account its appointment now names");
    assert_eq!(change.base.as_ref().expect("the give-up copy").origin.account, fresh, "and so does the copy a give-up puts back");
}

/// An edit saved on an appointment of a public calendar that repair removes goes with the
/// mirror: the calendar may only be read, so there is nothing of it to send, and an edit left
/// standing would outlive the calendar that says so — and could yet reach the server once that
/// mirror's number stands under a different calendar. Renumbering never rode this edit anyway
/// (#1365 review, #1270 review).
#[test]
fn an_edit_saved_on_a_public_appointment_goes_with_its_removed_mirror() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let event = mb
        .add_event(Event { calendar: 46, origin: Origin { account: OUT_OF_RANGE, id: "e-9".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let base = Event { calendar: 46, origin: Origin { account: OUT_OF_RANGE, id: "e-9".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: OUT_OF_RANGE,
        kind: EventChangeKind::Update,
        event,
        remote: "e-9".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.calendar(46).is_none(), "the unpicked mirror goes");
    assert!(mb.event_changes.is_empty(), "and the phantom edit goes with it rather than ride on as an upload attempt");
}

/// Changes to a mirror that kept no server copy of the appointment — a saved forward without
/// its base, and a queued deletion the file still holds the appointment for — are recognised by
/// the appointment itself, so the queue is filtered while the mirror's appointments still stand.
/// Filtered after they leave, such a change would ride on: the forward stuck forever, and the
/// deletion past every check the removed calendar used to be (#1270 review).
#[test]
fn baseless_changes_are_dropped_while_the_mirrors_appointments_can_still_recognise_them() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    // (An in-range account: nothing here renumbers, so each change names its account plainly.)
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 47,
        name: "Work".into(),
        origin: Origin { account: 7, id: "cal-work".into(), ..Default::default() },
        ..Default::default()
    });
    let origin = |id: &str| Origin { account: 7, id: id.into(), ..Default::default() };
    mb.events.insert(90, std::sync::Arc::new(Event { id: 90, calendar: 46, origin: origin("e-90"), ..Default::default() }));
    mb.events.insert(91, std::sync::Arc::new(Event { id: 91, calendar: 46, origin: origin("e-91"), ..Default::default() }));
    mb.events.insert(92, std::sync::Arc::new(Event { id: 92, calendar: 47, origin: origin("e-92"), ..Default::default() }));
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Forward,
        event: 90,
        remote: "e-90".into(),
        base: None,
        ..Default::default()
    });
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 91,
        remote: "e-91".into(),
        base: None,
        ..Default::default()
    });
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 92,
        remote: "e-92".into(),
        base: None,
        ..Default::default()
    });
    mb.repair();
    assert!(mb.calendar(46).is_none(), "the unpicked mirror goes");
    assert!(mb.event(90).is_none() && mb.event(91).is_none(), "and its cached appointments with it");
    let left: Vec<Id> = mb.event_changes.iter().map(|c| c.event).collect();
    assert_eq!(left, [92], "the two baseless changes were recognised while their appointments stood; the ordinary calendar's deletion waits on");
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

/// A Microsoft account's calendar groups carry the server's own names, and one may be named
/// like the public label: that calendar is an ordinary one, and its queued edit rides the
/// account's move — only an Exchange account's calendar of that group is a read-only mirror
/// (#1365 review).
#[test]
fn an_edit_in_a_calendar_named_like_a_public_folder_follows_its_account() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Microsoft, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 45,
        name: "Team".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "cal-1".into(), ..Default::default() },
        ..Default::default()
    });
    let event = mb
        .add_event(Event { calendar: 45, origin: Origin { account: OUT_OF_RANGE, id: "e-1".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let base = Event { calendar: 45, origin: Origin { account: OUT_OF_RANGE, id: "e-1".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: OUT_OF_RANGE,
        kind: EventChangeKind::Update,
        event,
        remote: "e-1".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    let fresh = mb.accounts.first().expect("the account stands").id;
    let change = mb.event_changes.first().expect("the edit waits on for the renamed account");
    assert_eq!(change.account, fresh, "a same-named group of a Microsoft calendar is no mirror");
}

/// The appointment a queued deletion deletes is gone from here already, so the change looks in
/// the copy it keeps for the calendar it deletes: when the file damaged that calendar's number
/// too, the copy follows the calendar's new number — one still naming the old number would hide
/// the read-only mirror from the check and let a phantom deletion ride the account's move
/// (#1365 review).
#[test]
fn a_queued_public_deletion_finds_its_mirror_under_the_calendar_s_new_number() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    let mut account = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Public Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(account);
    // (The mirror's own number was damaged too: the calendar repair gives it a fresh one.)
    mb.calendars.push(Calendar {
        id: ALSO_OUT_OF_RANGE,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.event_changes.push(EventChange {
        account: OUT_OF_RANGE,
        kind: EventChangeKind::Delete,
        event: 90,
        remote: "e-9".into(),
        base: Some(Box::new(Event {
            calendar: ALSO_OUT_OF_RANGE,
            origin: Origin { account: OUT_OF_RANGE, id: "e-9".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    let cal = mb.calendars.iter().find(|c| c.origin.id == "pf-holidays").expect("the picked mirror stands");
    let change = mb.event_changes.first().expect("the phantom deletion is left as it was");
    assert_eq!(change.base.as_ref().expect("the kept copy").calendar, cal.id, "the copy names the calendar's new number");
    assert_eq!(change.account, OUT_OF_RANGE, "and the deletion of a read-only mirror rides no account's move");
}

/// A move across accounts names its source account in the copy it keeps — the change's own
/// number is the destination's. When only the source needed a new number the copy follows it:
/// once the copy arrives, the deletion of the original is asked for under the source's number,
/// and one under the abandoned number could never leave (#1365 review).
#[test]
fn a_move_s_source_copy_follows_the_source_account_s_new_number() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    // (The source account lost its number; the destination keeps its own.)
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "sam@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 48,
        name: "Old".into(),
        origin: Origin { account: OUT_OF_RANGE, id: "cal-a".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 47,
        name: "New".into(),
        origin: Origin { account: 7, id: "cal-b".into(), ..Default::default() },
        ..Default::default()
    });
    // (The copy stands in the destination's calendar; the original is still on the source's
    // server, and its deletion only queues once the copy arrives there.)
    let copy =
        mb.add_event(Event { calendar: 47, origin: Origin { account: 7, id: "e-copy".into(), ..Default::default() }, ..Default::default() }).unwrap();
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Create,
        event: copy,
        replaces: "e-src".into(),
        base: Some(Box::new(Event {
            calendar: 48,
            origin: Origin { account: OUT_OF_RANGE, id: "e-src".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    let fresh = mb.accounts.iter().find(|a| a.email == "sam@example.org").expect("the source account stands").id;
    let change = mb.event_changes.first().expect("the move waits on for its source");
    assert_eq!(change.base.as_ref().expect("the kept copy").origin.account, fresh, "the source in the copy follows the source account");
}

/// A stale mirror taking the number an orphan appointment still names would make the mirror's
/// purge mistake that appointment for one of the mirror's cached events: the allocator leaves
/// such numbers to the orphan, which orphan recovery then files in a calendar of the mailbox's
/// own (#1365 review).
#[test]
fn a_stale_mirror_takes_no_number_an_orphan_appointment_still_names() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar { id: 40, name: "Calendar".into(), ..Default::default() });
    mb.calendars.push(Calendar {
        id: OUT_OF_RANGE,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    // (An appointment whose calendar the file lost, naming 41 — the number past the biggest
    // sound one, which is where the allocator is. A damaged file carries it so; the mailbox
    // files orphans like this only when it repairs.)
    let kept: Id = 5;
    mb.events.insert(kept, std::sync::Arc::new(Event { id: kept, calendar: 41, ..Default::default() }));
    mb.repair();
    assert!(mb.event(kept).is_some(), "the orphan reaches orphan recovery, not the mirror's purge");
    assert_eq!(mb.event(kept).expect("the appointment stands").calendar, 40, "the orphan lands in a calendar of the mailbox's own");
    assert!(mb.calendar(41).is_none(), "and no renumbered calendar took its number");
}

/// A mirror saved with the number 0 shares that number with the appointments kept on this
/// computer; when exactly one unpicked mirror of an Exchange account was saved that way, the
/// cached events naming that account go with the mirror, while appointments naming no account
/// stay the mailbox's own (#1365 review).
#[test]
fn an_unpicked_mirror_saved_as_zero_takes_its_cached_events_with_it() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 0,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let cached =
        mb.add_event(Event { calendar: 0, origin: Origin { account: 7, id: "e-1".into(), ..Default::default() }, ..Default::default() }).unwrap();
    let local =
        mb.add_event(Event { calendar: 0, origin: Origin { account: 0, id: "".into(), ..Default::default() }, ..Default::default() }).unwrap();
    mb.repair();
    assert!(mb.event(cached).is_none(), "the mirror's cached event goes with the mirror");
    assert!(mb.event(local).is_some(), "an appointment kept on this computer is not the mirror's");
}

/// An appointment the server never named that sits on an unpicked mirror's damaged reference is
/// the mailbox's own work: removing the mirror leaves it standing, and the orphan pass re-homes
/// it — only copies that carry the server's name go with the mirror (#1270 review round 26).
#[test]
fn an_ownerless_appointment_on_a_removed_unpicked_mirror_is_rehomed() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar { id: 40, name: "Work".into(), ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let local = mb.add_event(Event { calendar: 46, title: "Dentist".into(), ..Default::default() }).unwrap();
    let cached =
        mb.add_event(Event { calendar: 46, origin: Origin { account: 7, id: "e-1".into(), ..Default::default() }, ..Default::default() }).unwrap();
    mb.repair();
    assert!(mb.calendar(46).is_none(), "the unpicked mirror goes");
    assert!(mb.event(cached).is_none(), "its cached copy goes with it");
    assert!(mb.event(local).is_some(), "the appointment the server never named stands");
    assert_eq!(mb.event(local).expect("the appointment stands").calendar, 40, "and the orphan pass re-homes it to the mailbox's own");
}

/// The same under a number only stale mirrors shared: no pass can tell whose a copy under it
/// was, yet an appointment with no server name at all is still the mailbox's own work — it
/// stands for the orphan pass while the named copies go (#1270 review round 26).
#[test]
fn an_ownerless_appointment_under_a_number_only_stale_mirrors_shared_is_rehomed() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar { id: 40, name: "Work".into(), ..Default::default() });
    for (name, remote) in [("Public Holidays", "pf-holidays"), ("Team days", "pf-team")] {
        mb.calendars.push(Calendar {
            id: OUT_OF_RANGE,
            name: name.into(),
            group: PUBLIC_GROUP.into(),
            origin: Origin { account: 7, id: remote.into(), ..Default::default() },
            ..Default::default()
        });
    }
    let local = mb.add_event(Event { calendar: OUT_OF_RANGE, title: "Dentist".into(), ..Default::default() }).unwrap();
    let cached = mb
        .add_event(Event { calendar: OUT_OF_RANGE, origin: Origin { account: 7, id: "e-1".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    mb.repair();
    assert!(mb.event(cached).is_none(), "the mirror's cached copy goes");
    assert!(mb.event(local).is_some(), "the appointment the server never named stands");
    assert_eq!(mb.event(local).expect("the appointment stands").calendar, 40, "and the orphan pass re-homes it to the mailbox's own");
}

/// The confirmation that a server saw a moved appointment's copy names its account too: a
/// queued move waits for it under that number, so the record and the copy's account reference
/// follow the account's renumbering — one left at the abandoned number would let the original's
/// deletion go before the wait is over (#1365 review).
#[test]
fn a_move_s_copy_confirmation_follows_its_account() {
    use crate::remote::{EventChange, EventChangeKind, EventCheck};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "sam@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 45,
        name: "Work".into(),
        origin: Origin { account: OUT_OF_RANGE, id: "cal-a".into(), ..Default::default() },
        ..Default::default()
    });
    // (The copy of a move within sam's account: the server said yes, the copy is being awaited,
    // the original's deletion already waits with its wait on that confirmation.)
    mb.event_checks.push(EventCheck {
        account: OUT_OF_RANGE,
        kind: EventChangeKind::Create,
        event: 11,
        remote: "e-copy".into(),
        ..Default::default()
    });
    let base = Event { calendar: 45, origin: Origin { account: OUT_OF_RANGE, id: "e-src".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: OUT_OF_RANGE,
        kind: EventChangeKind::Delete,
        event: 11,
        remote: "e-src".into(),
        moved: "e-copy".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    // (And a move whose copy lives in sam's account from ada's: the change names the copy's
    // account for the same wait.)
    let other = Event { calendar: 45, origin: Origin { account: 7, id: "e-src2".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 12,
        remote: "e-src2".into(),
        moved: "e-copy2".into(),
        copy_account: OUT_OF_RANGE,
        base: Some(Box::new(other)),
        ..Default::default()
    });
    mb.repair();
    let fresh = mb.accounts.iter().find(|a| a.email == "sam@example.org").expect("sam's account stands").id;
    let check = mb.event_checks.first().expect("the confirmation stands");
    assert_eq!(check.account, fresh, "the confirmation follows the account that made the copy");
    let same = mb.event_changes.iter().find(|c| c.moved == "e-copy").expect("the same-account deletion stands");
    assert_eq!((same.account, same.copy_account), (fresh, 0), "the deletion follows too, its copy staying of the same account");
    let cross = mb.event_changes.iter().find(|c| c.moved == "e-copy2").expect("the cross-account deletion stands");
    assert_eq!(cross.copy_account, fresh, "and a move from another account follows the copy account's move");
}

/// The confirmation of a deletion keeps the calendar's number in the copy it saves too — the
/// download that finds the appointment gone confirms the check only under that number: when the
/// file damaged the calendar's number as well, the copy inside the check follows the calendar's
/// new one, or the confirmation could never land and the deletion would wait for ever (#1365
/// review).
#[test]
fn a_deletion_confirmation_s_copy_follows_the_calendar_s_new_number() {
    use crate::remote::{EventChangeKind, EventCheck};
    let mut mb = Mailbox::default();
    let mut account = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Public Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(account);
    mb.calendars.push(Calendar {
        id: ALSO_OUT_OF_RANGE,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.event_checks.push(EventCheck {
        account: OUT_OF_RANGE,
        kind: EventChangeKind::Delete,
        event: 90,
        remote: "e-9".into(),
        base: Some(Box::new(Event {
            calendar: ALSO_OUT_OF_RANGE,
            origin: Origin { account: OUT_OF_RANGE, id: "e-9".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    let cal = mb.calendars.iter().find(|c| c.origin.id == "pf-holidays").expect("the picked mirror stands");
    let check = mb.event_checks.first().expect("the confirmation stands");
    assert_eq!(check.base.as_ref().expect("the kept copy").calendar, cal.id, "the copy names the calendar's new number");
}

/// Zero is the number saved without one. When an ordinary calendar of the account was saved
/// under zero beside an unpicked mirror, the events under zero cannot be told apart by the
/// number alone: the mirror still goes, but an appointment naming that account stays — under
/// zero nobody can say whose it was (#1365 review).
#[test]
fn an_ordinary_calendar_saved_as_zero_keeps_the_events_under_it() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 0,
        name: "Work".into(),
        origin: Origin { account: 7, id: "cal-w".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 0,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let held =
        mb.add_event(Event { calendar: 0, origin: Origin { account: 7, id: "e-1".into(), ..Default::default() }, ..Default::default() }).unwrap();
    mb.repair();
    assert!(mb.event(held).is_some(), "with an ordinary calendar saved under 0 too, the repair purges no events under it");
}

/// A saved account carries no number until the repair gives it one, and the number 0 is the
/// mailbox's own: an Exchange account saved under 0 owns no events under it, so its stale
/// mirror takes none of the mailbox's own appointments with it (#1365 review).
#[test]
fn an_account_saved_as_zero_owns_no_events_under_zero() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 0, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 0,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 0, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let own = mb.add_event(Event { calendar: 0, origin: Origin { account: 0, id: "".into(), ..Default::default() }, ..Default::default() }).unwrap();
    mb.repair();
    assert!(mb.event(own).is_some(), "appointments naming no account stay the mailbox's own, though a saved Exchange account bears 0");
}

/// When two Exchange accounts share a damaged number, it is unclear which of their unpicked
/// mirrors the events saved under zero belong to — and neither account is renumbered: no cached
/// event goes (#1365 review).
#[test]
fn events_under_a_shared_account_number_stay_when_its_mirrors_lie_under_zero() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "sam@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 0,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 0,
        name: "Public Birthdays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-birthdays".into(), ..Default::default() },
        ..Default::default()
    });
    let held = mb
        .add_event(Event { calendar: 0, origin: Origin { account: OUT_OF_RANGE, id: "e-1".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    mb.repair();
    assert!(mb.event(held).is_some(), "under a shared account number the events under zero stay: neither mirror may claim them");
}

/// A pick protects the kind of mirror it is: the file saved a public calendar under a server id
/// the account picked as an address book — the folder that id stands for is of one kind, and the
/// book's pick says nothing for the calendar (#1365 review).
#[test]
fn a_contacts_pick_protects_no_public_calendar() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut account = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-team".into(), name: "Team book".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(account);
    mb.calendars.push(Calendar {
        id: 9,
        name: "Team calendar".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-team".into(), ..Default::default() },
        ..Default::default()
    });
    let cached =
        mb.add_event(Event { calendar: 9, origin: Origin { account: 7, id: "e-1".into(), ..Default::default() }, ..Default::default() }).unwrap();
    mb.repair();
    assert!(mb.calendar(9).is_none(), "a calendar under an id picked as a book is no shown mirror");
    assert!(mb.event(cached).is_none(), "and its cached events go with it");
}

/// The same the other way round: a calendar's pick keeps a calendar, not an address book the
/// file saved under the same server id (#1365 review).
#[test]
fn a_calendar_pick_protects_no_public_book() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut account = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-team".into(), name: "Team calendar".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(account);
    mb.contact_folders.push(ContactFolder { id: 12, account: 7, remote: "pf-team".into(), owner: FolderOwner::Public, ..Default::default() });
    let contact = mb.add_contact(Contact { folder: 12, origin: Origin { account: 7, id: "p-1".into(), ..Default::default() }, ..Default::default() });
    mb.repair();
    assert!(mb.contact(contact).is_none(), "a book under an id picked as a calendar is no shown mirror, and its contacts go with it");
}

/// A Microsoft account and a later Exchange account saved the same valid number: the number
/// stands with the first of them, and its calendar of the public group's name is nobody's
/// mirror — the zero-ID purge follows that ownership rule (#1365 review).
#[test]
fn an_exchange_under_a_microsoft_number_owns_no_events_under_zero() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 5, email: "ada@example.org".into(), kind: AccountKind::Microsoft, ..Default::default() });
    mb.accounts.push(Account { id: 5, email: "sam@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 0,
        name: "Server holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 5, id: "cal-p".into(), ..Default::default() },
        ..Default::default()
    });
    let held =
        mb.add_event(Event { calendar: 0, origin: Origin { account: 5, id: "e-1".into(), ..Default::default() }, ..Default::default() }).unwrap();
    mb.repair();
    assert!(mb.event(held).is_some(), "the number's first owner stands with it, and its calendar keeps the events under it");
}

/// A calendar names an account the file lost, and that number is exactly the next one the
/// allocator holds: a renumbered account must not take it, or the orphan calendar would become
/// that account's unpicked mirror and lose its cached events (#1365 review).
#[test]
fn a_renumbered_account_takes_no_number_an_orphan_calendar_names() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "sam@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (The number 40 is the biggest sound one, so 41 is where the allocator stands — and 41 is
    // the account number the orphan calendar names.)
    mb.calendars.push(Calendar { id: 40, name: "Own".into(), origin: Origin::default(), ..Default::default() });
    mb.calendars.push(Calendar {
        id: 9,
        name: "Old public".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 41, id: "pf-old".into(), ..Default::default() },
        ..Default::default()
    });
    let kept =
        mb.add_event(Event { calendar: 9, origin: Origin { account: 41, id: "e-1".into(), ..Default::default() }, ..Default::default() }).unwrap();
    mb.repair();
    let sam = mb.accounts.iter().find(|a| a.email == "sam@example.org").expect("the account stands");
    assert_ne!(sam.id, 41, "the renumbered account leaves the orphan calendar's number unclaimed");
    assert!(mb.calendar(9).is_some(), "the orphan calendar stands, unplaced as it is");
    assert!(mb.event(kept).is_some(), "and its cached events with it");
}

/// Repair gives an edited appointment a new key: the queued edit follows that key, as an edited
/// contact's does. Left at the old key, the next sync finds no event for it and drops the edit,
/// replacing the owner's edited copy with the server's (#1365 review).
#[test]
fn a_queued_edit_follows_the_new_key_of_its_renumbered_appointment() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 45,
        name: "Work".into(),
        origin: Origin { account: OUT_OF_RANGE, id: "cal-1".into(), ..Default::default() },
        ..Default::default()
    });
    // (Put in as a file would hold it: `add_event` gives a number of its own.)
    let stale = ALSO_OUT_OF_RANGE;
    mb.events.insert(
        stale,
        std::sync::Arc::new(Event {
            id: stale,
            calendar: 45,
            title: "Kickoff".into(),
            origin: Origin { account: OUT_OF_RANGE, id: "e-1".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    let base = Event { calendar: 45, origin: Origin { account: OUT_OF_RANGE, id: "e-1".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: OUT_OF_RANGE,
        kind: EventChangeKind::Update,
        event: ALSO_OUT_OF_RANGE,
        remote: "e-1".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    let fresh_account = mb.accounts.first().expect("the account stands").id;
    let held = mb.events.values().find(|e| e.title == "Kickoff").expect("the appointment stands").id;
    assert_ne!(held, ALSO_OUT_OF_RANGE, "repair gave the appointment a new key");
    let change = mb.event_changes.first().expect("the edit waits on");
    assert_eq!((change.account, change.event), (fresh_account, held), "the edit names the appointment's new key");
    assert!(mb.events.contains_key(&change.event), "and the queue finds its event again");
    assert_eq!(change.base.as_ref().expect("the give-up copy").origin.account, fresh_account, "and the account it now names");
    // (A deletion's key for an event that isn't here keeps its id: there is no new key for it.)
    mb.event_changes.push(EventChange { account: fresh_account, kind: EventChangeKind::Delete, event: stale, ..Default::default() });
    mb.repair();
    assert!(mb.event_changes.iter().any(|c| c.event == stale), "the deletion of a gone event waits under the id it had");
}

/// A local appointment without a calendar is repaired onto a calendar of the mailbox's own —
/// never onto a retained public mirror: closing that pick takes the calendar and everything
/// standing on it with it, so the appointment would be lost (#1365 review).
#[test]
fn a_repaired_orphan_avoids_the_public_mirror() {
    let mut mb = Mailbox::default();
    let mut account = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Public Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(account);
    // (The first calendar in the file is the retained mirror: repair sees it before any local
    // calendar of its own.)
    mb.calendars.push(Calendar {
        id: 80,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.events.insert(90, std::sync::Arc::new(Event { id: 90, calendar: 999, title: "Orphan".into(), ..Default::default() }));
    mb.repair();
    let held = mb.event(90).expect("the appointment stands");
    assert_ne!(held.calendar, 80, "the orphan isn't filed in the public mirror");
    assert!(mb.calendar(held.calendar).is_some_and(|c| c.group != PUBLIC_GROUP), "it stands on a calendar of the mailbox's own: {:?}", held.calendar);
    assert!(mb.calendars.iter().any(|c| c.id == 80), "the picked mirror itself is kept");
}

/// A queued change to a public mirror that repair removes would outlive the calendar that says
/// it isn't the owner's to send: the send-time rights check finds no mirror to stop it, and a
/// saved deletion would ask the server about an appointment the mirror no longer keeps. The
/// change goes with its mirror; an ordinary calendar's edit stays queued (#1270 review).
#[test]
fn a_queued_change_to_a_removed_public_mirror_goes_with_it() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (No pick on the account: the mirror is stale, and repair removes it.)
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let base = Event { calendar: 46, origin: Origin { account: 7, id: "e-9".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 90,
        remote: "e-9".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    // (An ordinary calendar's edit of the same account: nobody's mirror, it waits as it stood.)
    mb.calendars.push(Calendar { id: 47, name: "Calendar".into(), ..Default::default() });
    let kept =
        mb.add_event(Event { calendar: 47, origin: Origin { account: 7, id: "e-3".into(), ..Default::default() }, ..Default::default() }).unwrap();
    let kept_base = Event { calendar: 47, origin: Origin { account: 7, id: "e-3".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Update,
        event: kept,
        remote: "e-3".into(),
        base: Some(Box::new(kept_base)),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.calendar(46).is_none(), "the stale mirror went");
    assert!(
        mb.event_changes.iter().all(|c| c.event != 90),
        "the mirror's queued deletion goes with it: {:?}",
        mb.event_changes.iter().map(|c| (c.account, c.event)).collect::<Vec<_>>()
    );
    assert!(mb.event_changes.iter().any(|c| c.event == kept), "the ordinary calendar's edit stays queued");
}

/// A Microsoft account's calendar groups carry the server's own names, and one may be named
/// like the public label: that calendar is an ordinary one, and an orphan appointment may still
/// be repaired onto it. Only an Exchange account's calendar of that group is a mirror — and a
/// mirror whose account is gone stays out of the fallback too (#1270 review).
#[test]
fn an_orphan_goes_onto_a_calendar_named_like_a_public_folder_that_is_nobody_s_mirror() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 9, email: "ada@example.org".into(), kind: AccountKind::Microsoft, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 80,
        name: "Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 9, id: "cal-1".into(), ..Default::default() },
        ..Default::default()
    });
    // (One the server has: the mailbox's own would go to a calendar no server keeps.)
    let origin = Origin { account: 9, id: "ev-1".into(), ..Default::default() };
    mb.events.insert(90, std::sync::Arc::new(Event { id: 90, calendar: 999, title: "Orphan".into(), origin, ..Default::default() }));
    mb.repair();
    let held = mb.event(90).expect("the appointment stands");
    assert_eq!(held.calendar, 80, "a Microsoft calendar of that group name is no mirror: the orphan goes there");
}

/// A public mirror whose account the file lost is still a mirror: an unasked appointment isn't
/// repaired onto a calendar nothing reads any more (#1270 review).
#[test]
fn an_orphan_avoids_a_public_mirror_whose_account_is_gone() {
    let mut mb = Mailbox::default();
    mb.calendars.push(Calendar {
        id: 80,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.events.insert(90, std::sync::Arc::new(Event { id: 90, calendar: 999, title: "Orphan".into(), ..Default::default() }));
    mb.repair();
    let held = mb.event(90).expect("the appointment stands");
    assert_ne!(held.calendar, 80, "a mirror of a gone account is no place for an unasked appointment");
}

/// Two picked calendars may share one local number while each stands under its own damaged
/// account: after repair renumbers both accounts, every cached event follows its own calendar's
/// account — the second calendar's remap must not overwrite the first's, or the first's events
/// keep naming the abandoned number and come back as second copies. And the shared number is
/// split between them: the engine forgets calendars by that number, so one number for both
/// mirrors would make closing Ada's pick empty Bob's cache too (#1270 review).
#[test]
fn two_calendars_sharing_a_number_each_take_their_own_account_s_remap() {
    let mut mb = Mailbox::default();
    for (id, email, remote) in [(OUT_OF_RANGE, "ada@example.org", "pf-holidays-a"), (ALSO_OUT_OF_RANGE, "bob@example.org", "pf-holidays-b")] {
        let mut account = Account { id, email: email.into(), kind: AccountKind::Exchange, ..Default::default() };
        account.opened_public.push(PublicFolder { id: remote.into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar });
        mb.accounts.push(account);
        mb.calendars.push(Calendar {
            id: 40,
            name: "Holidays".into(),
            group: PUBLIC_GROUP.into(),
            origin: Origin { account: id, id: remote.into(), ..Default::default() },
            ..Default::default()
        });
    }
    let ea = mb
        .add_event(Event { calendar: 40, origin: Origin { account: OUT_OF_RANGE, id: "e-a".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let eb = mb
        .add_event(Event {
            calendar: 40,
            origin: Origin { account: ALSO_OUT_OF_RANGE, id: "e-b".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    mb.repair();
    let ada = mb.accounts.iter().find(|a| a.email == "ada@example.org").expect("the first account stands").id;
    let bob = mb.accounts.iter().find(|a| a.email == "bob@example.org").expect("the second account stands").id;
    assert!(ada != OUT_OF_RANGE && ada < OUT_OF_RANGE, "the first account got a fresh number: {ada}");
    assert!(bob != ALSO_OUT_OF_RANGE && bob < ALSO_OUT_OF_RANGE, "and so the second: {bob}");
    assert_eq!(mb.event(ea).expect("the first event stands").origin.account, ada, "its event follows its own account");
    assert_eq!(mb.event(eb).expect("the second event stands").origin.account, bob, "and the second's remap didn't overwrite the first");
    let ada_cal = mb.calendars.iter().find(|c| c.origin.account == ada).expect("the first mirror stands").id;
    let bob_cal = mb.calendars.iter().find(|c| c.origin.account == bob).expect("the second mirror stands").id;
    assert_ne!(ada_cal, bob_cal, "the shared number was split: forgetting one pick's calendar leaves the other's");
    assert_eq!(mb.event(ea).expect("the first event stands").calendar, ada_cal, "and each event was filed onto its own calendar");
    assert_eq!(mb.event(eb).expect("the second event stands").calendar, bob_cal, "under the number its own calendar now holds");
    // (What closing a pick does: forget by the calendar's own number. With the numbers split
    // there is one calendar and one set of cached events under each — Bob's mirror and its
    // appointment stand when Ada's pick is closed (#1270 review).)
    mb.calendars.retain(|c| c.id != ada_cal);
    let live: Vec<Id> = mb.events.iter().filter(|(_, e)| mb.calendars.iter().any(|c| c.id == e.calendar)).map(|(id, _)| *id).collect();
    assert_eq!(live, [eb], "the other mirror keeps exactly its own cache");
}

/// An ordinary calendar that shares a mirror's local number is not that mirror: its queued edit
/// follows the account that got renumbered, while the mirror's own edit is no edit a public
/// folder may carry (#1270 review).
#[test]
fn an_ordinary_calendar_under_a_mirrors_number_keeps_its_queued_edit_own() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: ALSO_OUT_OF_RANGE, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 40,
        name: "Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 40,
        name: "Work".into(),
        origin: Origin { account: ALSO_OUT_OF_RANGE, id: "cal-work".into(), ..Default::default() },
        ..Default::default()
    });
    mb.events.insert(
        90,
        std::sync::Arc::new(Event {
            id: 90,
            calendar: 40,
            origin: Origin { account: OUT_OF_RANGE, id: "e-90".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    mb.events.insert(
        91,
        std::sync::Arc::new(Event {
            id: 91,
            calendar: 40,
            origin: Origin { account: ALSO_OUT_OF_RANGE, id: "e-91".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    // (The first change sits on the mirror's own event, the second on Bob's ordinary calendar's —
    // both calendars answer to number 40.)
    mb.event_changes.push(EventChange { account: OUT_OF_RANGE, kind: EventChangeKind::Update, event: 90, base: None, ..Default::default() });
    mb.event_changes.push(EventChange { account: ALSO_OUT_OF_RANGE, kind: EventChangeKind::Update, event: 91, base: None, ..Default::default() });
    mb.repair();
    let ada_new = mb.accounts.iter().find(|a| a.email == "ada@example.org").expect("ada stands").id;
    let bob_new = mb.accounts.iter().find(|a| a.email == "bob@example.org").expect("bob stands").id;
    let work = mb.calendars.iter().find(|c| c.origin.id == "cal-work").expect("the ordinary calendar stands");
    assert_eq!(work.id, 40, "the shared number was split with the ordinary row keeping it — a mirror's number does not outlive its pick");
    let holidays = mb.calendars.iter().find(|c| c.origin.id == "pf-holidays").expect("the mirror stands");
    assert_ne!(holidays.id, 40, "and the mirror moved to a number of its own");
    let mine = mb.event_changes.iter().find(|c| c.event == 91).expect("Bob's edit waits on");
    assert_eq!(
        mine.account, bob_new,
        "the ordinary calendar's edit follows its account — sharing a number with the mirror did not pass it for a public edit"
    );
    let mirror_edit = mb.event_changes.iter().find(|c| c.event == 90);
    assert!(mirror_edit.is_none_or(|c| c.account != ada_new), "the mirror's own edit is no edit to remap: {mirror_edit:?}");
}

/// A deletion check kept a copy of the appointment under the number and the owner the file
/// saved: when the account is renumbered and the number split, the check looks its calendar up
/// by the repaired owner too — a base left under the abandoned number keeps the stale calendar
/// id, and the whole read under the new one can no longer confirm the deletion (#1270 review).
#[test]
fn a_deletion_check_finds_its_split_calendar_by_the_repaired_owner() {
    use crate::remote::{EventChangeKind, EventCheck};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: ALSO_OUT_OF_RANGE, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 40,
        name: "Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 40,
        name: "Work".into(),
        origin: Origin { account: ALSO_OUT_OF_RANGE, id: "cal-work".into(), ..Default::default() },
        ..Default::default()
    });
    mb.events.insert(
        91,
        std::sync::Arc::new(Event {
            id: 91,
            calendar: 40,
            origin: Origin { account: ALSO_OUT_OF_RANGE, id: "e-91".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    mb.event_checks.push(EventCheck {
        account: ALSO_OUT_OF_RANGE,
        kind: EventChangeKind::Delete,
        event: 92,
        remote: "e-92".into(),
        base: Some(Box::new(Event {
            id: 92,
            calendar: 40,
            origin: Origin { account: ALSO_OUT_OF_RANGE, id: "e-92".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    let bob_new = mb.accounts.iter().find(|a| a.email == "bob@example.org").expect("bob stands").id;
    let work = mb.calendars.iter().find(|c| c.origin.id == "cal-work").expect("the ordinary calendar stands");
    let check = mb.event_checks.iter().find(|c| c.event == 92).expect("the check waits on");
    assert_eq!(check.account, bob_new, "the check follows its account");
    let base = check.base.as_ref().expect("the kept copy stands");
    assert_eq!(base.origin.account, bob_new, "and so does the owner the copy names");
    assert_eq!(base.calendar, work.id, "the copy's calendar is the number that calendar holds now: a whole read of it can confirm the deletion");
}

/// A deletion's saved copy and a deletion check's that name no owner follow the record's own
/// account through the split of a shared calendar number: the copy would look its calendar up
/// under the owner "nobody" and keep the abandoned number, and a whole read of the repaired
/// calendar could not confirm the deletion (#1270 review).
#[test]
fn an_ownerless_deletion_base_follows_its_records_account_through_the_split() {
    use crate::remote::{EventChange, EventChangeKind, EventCheck};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: ALSO_OUT_OF_RANGE, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 40,
        name: "Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 40,
        name: "Work".into(),
        origin: Origin { account: ALSO_OUT_OF_RANGE, id: "cal-work".into(), ..Default::default() },
        ..Default::default()
    });
    let base = |remote: &str| {
        Some(Box::new(Event { calendar: 40, origin: Origin { account: 0, id: remote.into(), ..Default::default() }, ..Default::default() }))
    };
    mb.event_checks.push(EventCheck {
        account: ALSO_OUT_OF_RANGE,
        kind: EventChangeKind::Delete,
        event: 92,
        remote: "e-92".into(),
        base: base("e-92"),
        ..Default::default()
    });
    mb.event_changes.push(EventChange {
        account: ALSO_OUT_OF_RANGE,
        kind: EventChangeKind::Delete,
        event: 93,
        remote: "e-93".into(),
        base: base("e-93"),
        ..Default::default()
    });
    mb.repair();
    let work = mb.calendars.iter().find(|c| c.origin.id == "cal-work").expect("the ordinary calendar stands").id;
    assert_eq!(work, 40, "the shared number was split with the ordinary row keeping it — a mirror's number does not outlive its pick");
    let check = mb.event_checks.iter().find(|c| c.event == 92).expect("the check waits on");
    assert_eq!(check.base.as_ref().map(|b| b.calendar), Some(work), "the check's copy follows its record's account");
    let change = mb.event_changes.iter().find(|c| c.event == 93).expect("the deletion waits on");
    assert_eq!(change.base.as_ref().map(|b| b.calendar), Some(work), "and so does the queued deletion's");
}

/// The same for a number that was damaged and shared by two accounts' mirrors: the copy that
/// names no owner follows the record's account to that account's mirror (#1270 review).
#[test]
fn an_ownerless_deletion_base_follows_its_records_account_through_a_shared_damaged_number() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    let mut bob = Account { id: 8, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    bob.opened_public.push(PublicFolder { id: "pf-b".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(bob);
    for (account, remote) in [(7, "pf-a"), (8, "pf-b")] {
        mb.calendars.push(Calendar {
            id: ALSO_OUT_OF_RANGE,
            name: remote.into(),
            group: PUBLIC_GROUP.into(),
            origin: Origin { account, id: remote.into(), ..Default::default() },
            ..Default::default()
        });
    }
    mb.event_changes.push(EventChange {
        account: 8,
        kind: EventChangeKind::Delete,
        event: 93,
        remote: "e-93".into(),
        base: Some(Box::new(Event {
            calendar: ALSO_OUT_OF_RANGE,
            origin: Origin { account: 0, id: "e-93".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    let bob_cal = mb.calendars.iter().find(|c| c.origin.id == "pf-b").expect("Bob's mirror stands").id;
    assert_ne!(bob_cal, ALSO_OUT_OF_RANGE, "the damaged number was replaced");
    // (The copy follows Bob's own mirror, not Ada's: the deletion names Bob, and a copy on Ada's
    // calendar would be a mirror the late purge can't tell is Bob's.)
    let change = mb.event_changes.iter().find(|c| c.event == 93).expect("the deletion waits on");
    assert_eq!(change.base.as_ref().map(|b| b.calendar), Some(bob_cal), "the copy names Bob's calendar: {:?}", mb.event_changes);
}

/// A deletion check waiting on a stale mirror leaves with the mirror: a read of another calendar
/// can never confirm what the removed calendar held. A check on a calendar that stands waits on
/// (#1270 review).
#[test]
fn a_stale_mirrors_deletion_check_goes_with_it() {
    use crate::remote::{EventChangeKind, EventCheck};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 47,
        name: "Work".into(),
        origin: Origin { account: 7, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    for (event, calendar, remote) in [(92, 46, "e-mirror"), (93, 47, "e-work")] {
        mb.event_checks.push(EventCheck {
            account: 7,
            kind: EventChangeKind::Delete,
            event,
            remote: remote.into(),
            base: Some(Box::new(Event { calendar, origin: Origin { account: 7, id: remote.into(), ..Default::default() }, ..Default::default() })),
            ..Default::default()
        });
    }
    // (A check of something made, which only a damaged file gives a saved copy: it stays.)
    mb.event_checks.push(EventCheck {
        account: 7,
        event: 500,
        remote: "made-there".into(),
        base: Some(Box::new(Event { calendar: 46, origin: Origin { account: 7, ..Default::default() }, ..Default::default() })),
        ..Default::default()
    });
    mb.repair();
    let remotes: Vec<&str> = mb.event_checks.iter().filter(|c| c.kind == EventChangeKind::Delete).map(|c| c.remote.as_str()).collect();
    assert_eq!(remotes, ["e-work"], "the mirror's check went with it, the ordinary calendar's waits: {remotes:?}");
    assert!(mb.event_checks.iter().any(|c| c.remote == "made-there"), "the copy's check stays: {:?}", mb.event_checks);
}

/// A live event the repair keyed anew under an id an absent event's deletion waits for is no
/// evidence about that deletion when the accounts are renumbered too: the deletion follows its
/// own account to the number the account now holds (#1270 review).
#[test]
fn a_deletion_follows_a_renumbered_account_though_an_unrelated_event_holds_its_id() {
    use crate::remote::{EventChange, EventChangeKind};
    const TOP: Id = 1 << 53;
    let mut mb = Mailbox::default();
    mb.folders.push(Folder { id: TOP, ..Default::default() });
    mb.accounts.push(Account { id: TOP + 8, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: TOP + 8, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 47,
        name: "Work".into(),
        origin: Origin { account: TOP + 8, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    mb.events.insert(
        TOP + 7,
        std::sync::Arc::new(Event {
            id: TOP + 7,
            calendar: 46,
            title: "Ascension".into(),
            origin: Origin { account: TOP + 8, id: "ev-mirror".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    mb.event_changes.push(EventChange {
        account: TOP + 8,
        kind: EventChangeKind::Delete,
        event: TOP + 1,
        remote: "ev-ordinary".into(),
        base: Some(Box::new(Event {
            calendar: 47,
            origin: Origin { account: TOP + 8, id: "ev-ordinary".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    let account = mb.accounts[0].id;
    assert_ne!(account, TOP + 8, "the account got a number in range");
    let change = mb.event_changes.iter().find(|c| c.remote == "ev-ordinary").expect("the ordinary deletion waits on");
    assert_eq!(change.account, account, "it follows its account: an upload for that account selects it");
    assert_eq!(change.base.as_ref().map(|b| b.origin.account), Some(account), "and so does its saved copy");
}

/// An occurrence deletion has no server name of its own (its series has): an empty name is no
/// licence to read any event at its number as the one it is about (#1270 review).
#[test]
fn an_occurrence_deletion_is_not_taken_for_a_stale_mirrors_event_by_its_number() {
    use crate::remote::{EventChange, EventChangeKind};
    const TOP: Id = 1 << 53;
    let mut mb = Mailbox::default();
    mb.folders.push(Folder { id: TOP, ..Default::default() });
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 47,
        name: "Work".into(),
        origin: Origin { account: 7, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    mb.events.insert(
        TOP + 7,
        std::sync::Arc::new(Event {
            id: TOP + 7,
            calendar: 46,
            origin: Origin { account: 7, id: "ev-mirror".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Delete,
        event: TOP + 1,
        series: "ev-series".into(),
        occurrence: 1_800_000_000,
        base: Some(Box::new(Event {
            calendar: 47,
            origin: Origin { account: 7, id: "ev-series".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.events.values().all(|e| e.origin.id != "ev-mirror"), "the stale mirror's event went with it");
    assert!(mb.event_changes.iter().any(|c| c.series == "ev-series"), "the occurrence deletion waits on: {:?}", mb.event_changes);
}

/// A mirror saved under the number 0 goes with its cached events, but not an unrelated deletion
/// whose event number a repair-keyed event now holds: the change leaves by the server's name of
/// the event, not by the number alone (#1270 review).
#[test]
fn the_zero_numbered_mirror_cleanup_keeps_a_deletion_that_only_shares_an_event_number() {
    use crate::remote::{EventChange, EventChangeKind};
    const TOP: Id = 1 << 53;
    let mut mb = Mailbox::default();
    mb.folders.push(Folder { id: TOP, ..Default::default() });
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 0,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 47,
        name: "Work".into(),
        origin: Origin { account: 7, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    mb.events.insert(
        TOP + 7,
        std::sync::Arc::new(Event {
            id: TOP + 7,
            calendar: 0,
            origin: Origin { account: 7, id: "ev-mirror".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Delete,
        event: TOP + 1,
        remote: "ev-ordinary".into(),
        base: Some(Box::new(Event {
            calendar: 47,
            origin: Origin { account: 7, id: "ev-ordinary".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.events.values().all(|e| e.origin.id != "ev-mirror"), "the stale mirror's event went with it");
    assert!(mb.event_changes.iter().any(|c| c.remote == "ev-ordinary"), "the ordinary deletion waits on: {:?}", mb.event_changes);
}

/// A recovered server event must not keep an abandoned account number that another account has
/// taken: the split has already resolved its owner, and repair files it under that owner.
#[test]
fn a_recovered_event_keeps_the_owner_resolved_by_the_split() {
    const TOP: Id = 1 << 53;
    let mut mb = Mailbox::default();
    mb.folders.push(Folder { id: TOP, ..Default::default() });
    mb.accounts.push(Account { id: TOP + 3, email: "b@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    let mut ada = Account { id: TOP + 1, email: "a@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-a".into(), name: "A public".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: TOP + 2, email: "c@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 40,
        name: "C work".into(),
        origin: Origin { account: TOP + 2, id: "c-main".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 46,
        name: "A public".into(),
        group: PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account: TOP + 1, id: "pf-a".into(), ..Default::default() },
        ..Default::default()
    });
    let event = mb
        .add_event(Event { calendar: 46, origin: Origin { account: TOP + 3, id: "ev-b".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    mb.repair();
    let bob = mb.accounts.iter().find(|a| a.email == "b@example.org").expect("Bob stands").id;
    let recovered = mb.event(event).expect("the recovered event stands");
    assert_eq!(recovered.origin.account, bob, "the event follows the owner resolved by the split, not the new holder of its old number");
}

/// The same recovery with the mirror not picked: the event is rehomed with its resolved owner
/// before the stale mirror and its cache are removed.
#[test]
fn a_recovered_event_is_rehomed_before_a_stale_mirror_is_purged() {
    const TOP: Id = 1 << 53;
    let mut mb = Mailbox::default();
    mb.folders.push(Folder { id: TOP, ..Default::default() });
    mb.accounts.push(Account { id: TOP + 3, email: "b@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: TOP + 1, email: "a@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: TOP + 2, email: "c@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 40,
        name: "C work".into(),
        origin: Origin { account: TOP + 2, id: "c-main".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 46,
        name: "A public".into(),
        group: PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account: TOP + 1, id: "pf-a".into(), ..Default::default() },
        ..Default::default()
    });
    let event = mb
        .add_event(Event { calendar: 46, origin: Origin { account: TOP + 3, id: "ev-b".into(), ..Default::default() }, ..Default::default() })
        .unwrap();

    let fixed = mb.repair();
    let bob = mb.accounts.iter().find(|a| a.email == "b@example.org").expect("Bob stands").id;
    let recovered = mb.event(event).expect("the recovered event stands");
    assert_eq!(recovered.origin.account, bob, "the resolved owner survives the stale-removal path");
    // (Not in C's: it would leave with that calendar, CodeRabbit on #3184.)
    let home = mb.calendar(recovered.calendar).expect("the event is rehomed before the mirror is purged");
    assert!(home.origin.is_local() && home.group != PUBLIC_GROUP, "in a calendar of the mailbox's own: {home:?}");
    assert_eq!(recovered.origin.id, "ev-b");
    assert!(mb.calendar(46).is_none(), "the unpicked mirror is removed");
    assert!(mb.calendar(40).is_some(), "the ordinary calendar remains");
    assert!(fixed.iter().any(|s| s == "calendars of public folders no longer shown removed"));
}

/// Two accounts swap their damaged numbers in the repair. An item that names Bob's original number
/// but lies in Ada's stale book or calendar is Bob's, not the mirror's: the purge reads numbers as
/// repaired, and Bob's original number is Ada's new one — the item stays for the orphan recovery,
/// while Ada's own cached ones go with her mirror (#1270 review).
#[test]
fn a_swap_of_account_numbers_does_not_make_bobs_items_the_stale_mirrors() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{Contact, Id};
    const TOP: Id = 1 << 53;
    let mut mb = Mailbox::default();
    mb.folders.push(Folder { id: TOP, ..Default::default() });
    mb.accounts.push(Account { id: TOP + 2, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: TOP + 1, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: TOP + 2, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.contact_folders.push(ContactFolder { id: 60, account: TOP + 2, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    let event =
        |account: Id, remote: &str| Event { calendar: 46, origin: Origin { account, id: remote.into(), ..Default::default() }, ..Default::default() };
    let hers = mb.add_event(event(TOP + 2, "ev-ada")).unwrap();
    let his = mb.add_event(event(TOP + 1, "ev-bob")).unwrap();
    let contact =
        |account: Id, remote: &str| Contact { folder: 60, origin: Origin { account, id: remote.into(), ..Default::default() }, ..Default::default() };
    let her_contact = mb.add_contact(contact(TOP + 2, "c-ada"));
    let his_contact = mb.add_contact(contact(TOP + 1, "c-bob"));
    mb.repair();
    assert!(mb.event(hers).is_none() && mb.contact(her_contact).is_none(), "Ada's own cached items went with her stale mirror");
    assert!(mb.event(his).is_some(), "the appointment that names Bob's original number stays for the recovery");
    assert!(mb.contact(his_contact).is_some(), "and so does the contact");
}

/// An unpicked public calendar of one account and an ordinary calendar of another share a number
/// that a third account's appointment keeps the repair from splitting. Ada's cached appointment is
/// identifiable by her account, and the survivor under the number is another account's row: it goes
/// with her mirror, while the third account's stays (#1270 review).
#[test]
fn a_mirrors_identifiable_events_go_though_another_accounts_calendar_survives_under_its_number() {
    let mut mb = Mailbox::default();
    for (id, email) in [(7, "ada@example.org"), (8, "bob@example.org"), (9, "cy@example.org")] {
        mb.accounts.push(Account { id, email: email.into(), kind: AccountKind::Exchange, ..Default::default() });
    }
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Work".into(),
        origin: Origin { account: 8, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    let event =
        |account: Id, remote: &str| Event { calendar: 46, origin: Origin { account, id: remote.into(), ..Default::default() }, ..Default::default() };
    let hers = mb.add_event(event(7, "ev-ada")).unwrap();
    let his = mb.add_event(event(8, "ev-bob")).unwrap();
    // (A third account's appointment under the number: nobody can tell which calendar it was on,
    // so the number isn't split.)
    let third = mb.add_event(event(9, "ev-cy")).unwrap();
    mb.repair();
    assert!(mb.event(hers).is_none(), "the mirror's own appointment goes with it");
    assert!(mb.event(his).is_some() && mb.event(third).is_some(), "the others' stay");
}

/// A stale mirror that is the second calendar on a shared number, its account renumbered: the
/// split moves the mirror by the number its account holds now, and a queued deletion the account
/// renumber left at the original number is looked up by it too — it goes with the mirror instead
/// of outliving it (#1270 review).
#[test]
fn a_queued_deletion_of_a_split_stale_mirror_goes_with_it() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 40,
        name: "Work".into(),
        origin: Origin { account: 7, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 40,
        name: "Old holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-old".into(), ..Default::default() },
        ..Default::default()
    });
    mb.event_changes.push(EventChange {
        account: OUT_OF_RANGE,
        kind: EventChangeKind::Delete,
        event: 800,
        remote: "ev-b".into(),
        base: Some(Box::new(Event {
            calendar: 40,
            origin: Origin { account: OUT_OF_RANGE, id: "ev-b".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.calendars.iter().all(|c| c.origin.id != "pf-old"), "the stale mirror went");
    assert!(mb.event_changes.is_empty(), "and its queued deletion with it: {:?}", mb.event_changes);
}

/// The base of a saved change names the mirror's calendar under an account that is not the
/// mirror's — a file whose origin account was never filled in. The change's own account names
/// the mirror, and the broken copy must not pass that edit for an ordinary one (#1270 review).
#[test]
fn an_inconsistent_saved_origin_does_not_make_a_mirror_change_ordinary() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.calendars.push(Calendar {
        id: 40,
        name: "Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    // (The occurrence left the mailbox and the wait consumed the copy it kept: only the base
    // stands, and it names calendar 40 under no account at all.)
    mb.event_changes.push(EventChange {
        account: OUT_OF_RANGE,
        kind: EventChangeKind::Forward,
        event: 92,
        base: Some(Box::new(Event { id: 92, calendar: 40, ..Default::default() })),
        ..Default::default()
    });
    mb.repair();
    let ada_new = mb.accounts.iter().find(|a| a.email == "ada@example.org").expect("ada stands").id;
    assert_ne!(ada_new, OUT_OF_RANGE, "the account got a number of its own: {ada_new}");
    let change = mb.event_changes.iter().find(|c| c.event == 92).expect("the change waits on");
    assert_ne!(change.account, ada_new, "the mirror's own edit is no edit to remap, though its base names no owner: {change:?}");
}

/// A queued deletion of an occurrence the owner deleted can outlive both the event and the base
/// the wait consumed: nothing stands to look a mirror up by, and the change follows its own
/// account's renumbering rather than being left behind — one at the abandoned number is never
/// sent, and the server would keep the occurrence the owner deleted (#1270 review).
#[test]
fn a_queued_deletion_without_event_or_base_follows_its_account_renumbering() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: ALSO_OUT_OF_RANGE, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 40,
        name: "Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    // (A deletion from Bob's own account: no live event answers to that number and no base
    // stands beside the change.)
    mb.event_changes.push(EventChange { account: ALSO_OUT_OF_RANGE, kind: EventChangeKind::Delete, event: 93, base: None, ..Default::default() });
    mb.repair();
    let bob_new = mb.accounts.iter().find(|a| a.email == "bob@example.org").expect("bob stands").id;
    assert_ne!(bob_new, ALSO_OUT_OF_RANGE, "the account got a number of its own: {bob_new}");
    let change = mb.event_changes.iter().find(|c| c.event == 93).expect("the deletion waits on");
    assert_eq!(change.account, bob_new, "a queued deletion naming no event and no base follows its account to the new number");
}

/// A baseless forward whose account got renumbered: only a deletion is believed from its own
/// account. A forward names nothing to look a mirror up by, and one followed into the new
/// number could reach a public calendar the owner may only read (#1270 review).
#[test]
fn a_baseless_forward_of_a_renamed_account_stays_unsent() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.calendars.push(Calendar {
        id: 40,
        name: "Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.event_changes.push(EventChange { account: OUT_OF_RANGE, kind: EventChangeKind::Forward, event: 97, base: None, ..Default::default() });
    mb.repair();
    let ada_new = mb.accounts.iter().find(|a| a.email == "ada@example.org").expect("ada stands").id;
    assert_ne!(ada_new, OUT_OF_RANGE, "the account got a number of its own: {ada_new}");
    let change = mb.event_changes.iter().find(|c| c.event == 97).expect("the forward waits on");
    assert_eq!(
        change.account, OUT_OF_RANGE,
        "a baseless forward is no deletion the wait left behind: it stays at the abandoned number and goes unsent"
    );
}

/// An ordinary calendar the file gave the same number as a shown public folder's mirror: repair
/// can't split the two rows, and the mirror's number must not become where repaired
/// appointments pile up — closing the pick later takes that number's cached copies with it.
/// The default fallback skips the number whole, not only the mirror's row (#1270 review).
#[test]
fn an_orphan_appointment_stays_off_a_mirrors_shared_number() {
    let mut mb = Mailbox::default();
    let mut account = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-m".into(), name: "Public Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(account);
    // Two rows share number 40: the mirror of the shown public folder, and the file's own
    // ordinary calendar.
    mb.calendars.push(Calendar {
        id: 40,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-m".into(), ..Default::default() },
        ..Default::default()
    });
    // (Both saved under account 7: the events give no answer to which row owns the number, so
    // the repair lets the pair stand and the fallback is the one that must not walk into it.)
    mb.calendars.push(Calendar {
        id: 40,
        name: "Work".into(),
        origin: Origin { account: 7, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    // (An appointment whose calendar the file lost: orphan recovery files it by the default
    // calendar, which must not be the shared number.)
    let kept: Id = 9;
    mb.events.insert(kept, std::sync::Arc::new(Event { id: kept, calendar: 999, ..Default::default() }));
    mb.repair();
    let e = mb.event(kept).expect("the orphan stands");
    assert_ne!(e.calendar, 40, "the number a mirror stands under is no place for repaired appointments: {:?}", e.calendar);
    assert!(mb.calendar(e.calendar).is_some(), "the orphan lands in a calendar of the mailbox's own");
}

/// The repair renames a renumbered account's mirror events, but deliberately leaves the
/// mirror's own queued change at the abandoned number — the comparison that drops changes with
/// a stale mirror has to follow the rename, or the change outlives the mirror it belonged to
/// and reaches the send-time rights check with no mirror left to stop it (#1365 review).
#[test]
fn a_stale_mirror_s_queued_change_goes_with_it_even_after_the_account_was_renumbered() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    // (The cached appointment names the account, so the repair renames it — while the change
    // below is left at the abandoned number on purpose.)
    let event = mb
        .add_event(Event {
            calendar: 46,
            title: "Ascension".into(),
            origin: Origin { account: OUT_OF_RANGE, id: "e-9".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    // (The saved copy came from a file that never filled in the origin's account — the one
    // form where only the live appointment can still say the change is the mirror's.)
    let base = Event { calendar: 46, origin: Origin { id: "e-9".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: OUT_OF_RANGE,
        kind: EventChangeKind::Update,
        event,
        remote: "e-9".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.calendar(46).is_none(), "the unpicked mirror goes");
    assert!(mb.event(event).is_none(), "its cached appointment with it");
    assert!(
        mb.event_changes.iter().all(|c| c.event != event),
        "its queued change goes too, though the repair renamed the appointment's account and left the change at the abandoned number: {:?}",
        mb.event_changes.iter().map(|c| (c.account, c.event)).collect::<Vec<_>>()
    );
}

/// A queued deletion whose saved copy names a calendar number the file lost: the allocator must
/// not hand that number to a stale mirror it renumbers, or the mirror's purge reads the
/// deletion as one of its own and drops an appointment the owner deleted — which the server
/// would then keep (#1365 review).
#[test]
fn a_queued_deletion_naming_a_lost_calendar_waits_for_that_number() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (No pick: the mirror is stale, and its damaged number is what the allocator renews.)
    mb.calendars.push(Calendar {
        id: ALSO_OUT_OF_RANGE,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    // (The deletion names 8 — the file's biggest held id is the account's 7 (the mirror's own
    // damaged number is too big to count), so 8 is exactly what the allocator reaches when it
    // renews the mirror. The deletion's account is the mirror's own account, so a mirror
    // renewed to that number would take the deletion for its own.)
    let base = Event { calendar: 8, origin: Origin { account: 7, id: "e-del".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 90,
        remote: "e-del".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.calendars.iter().all(|c| c.group != PUBLIC_GROUP), "the stale mirror went");
    assert!(
        mb.event_changes.iter().any(|c| c.event == 90),
        "the owner's deletion stays queued: it names a calendar the mirror never was: {:?}",
        mb.event_changes.iter().map(|c| (c.account, c.event)).collect::<Vec<_>>()
    );
}

/// A picked mirror the file saved under 0 — the number of the appointments kept on this
/// computer — is moved up, and its cached appointments follow it by the account they name;
/// the mailbox's own appointments under 0 stay the mailbox's. A queued change's saved copy
/// follows too: left on 0 it finds no calendar at the rights check and slips through
/// unchecked (#1365 review).
#[test]
fn a_picked_mirror_saved_under_zero_takes_its_cached_appointments_with_it() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    let mut account = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Public Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(account);
    mb.calendars.push(Calendar {
        id: 0,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    // (The mirror's cached copy names the mirror's account; the mailbox's own appointment
    // names nobody's.)
    let cached: Id = 90;
    mb.events.insert(
        cached,
        std::sync::Arc::new(Event {
            id: cached,
            calendar: 0,
            title: "Ascension".into(),
            origin: Origin { account: 7, id: "e-9".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    let own: Id = 91;
    mb.events.insert(own, std::sync::Arc::new(Event { id: own, calendar: 0, title: "Dentist".into(), ..Default::default() }));
    let base = Event { calendar: 0, origin: Origin { account: 7, id: "e-9".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Update,
        event: cached,
        remote: "e-9".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    let mirror = mb.calendars.iter().find(|c| c.origin.id == "pf-holidays").expect("the picked mirror stands");
    assert_ne!(mirror.id, 0, "the mirror moved off the local appointments' number");
    assert_eq!(mirror.group, PUBLIC_GROUP, "and stayed the public mirror it is");
    let e = mb.event(cached).expect("the cached appointment stands");
    assert_eq!(e.calendar, mirror.id, "and followed the mirror it was cached for");
    let own = mb.event(own).expect("the mailbox's own appointment stands");
    assert_ne!(own.calendar, mirror.id, "and the local appointment didn't follow it");
    let change = mb.event_changes.iter().find(|c| c.event == cached).expect("the queued edit waits on");
    assert_eq!(change.base.as_ref().expect("the give-up copy").calendar, mirror.id, "and its saved copy names the mirror's new number");
}

/// A queued edit on a stale mirror whose account the repair renumbered goes with the mirror:
/// the account renumber leaves a change that resolves to a mirror at the number it was saved
/// under, so its saved copy is recognised by that original id — reading it through the fresh one
/// missed it, and the stranded change would later be sent against a calendar that no longer
/// exists (#1270 review).
#[test]
fn a_queued_edit_saves_its_base_at_the_original_account_number() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 40,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.event_changes.push(crate::remote::EventChange {
        account: OUT_OF_RANGE,
        kind: crate::remote::EventChangeKind::Update,
        event: 7,
        remote: "pf-7".into(),
        base: Some(Box::new(Event {
            id: 7,
            calendar: 40,
            origin: Origin { account: OUT_OF_RANGE, id: "pf-7".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.calendar(40).is_none(), "the stale mirror goes");
    assert!(mb.event_changes.is_empty(), "and the queued edit naming its saved copy goes with it, though the account it names was renumbered");
}

/// When the file holds a legal id right at its range, an ordinary calendar on the number just
/// above it and a picked mirror saved without a number, repair hands the mirror exactly the
/// broken number the ordinary calendar holds. A reference is then moved once, at the number the
/// file saved it under: an appointment on the mirror's zero follows the mirror to its fresh
/// number — not the ordinary calendar the mirror's fresh number just pushed one step further.
/// A sequential rewrite (zero onto the fresh number, then that number through the rename) handed
/// it to the wrong calendar (#1270 review).
#[test]
fn an_idless_appointment_follows_the_mirror_not_the_calendar_the_mirror_replaced() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account {
        id: 3,
        email: "ada@example.org".into(),
        kind: AccountKind::Exchange,
        opened_public: vec![PublicFolder { id: "pf-x".into(), name: "X".into(), kind: crate::PublicFolderKind::Calendar }],
        ..Default::default()
    });
    // (The mirror stands first: it is the first to take the number repair hands out next —
    // which is exactly the one the out-of-range calendar still holds.)
    mb.calendars.push(Calendar {
        id: 0,
        name: "X".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 3, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    // (A legal id at the very limit makes the number repair hands out the first broken one.)
    mb.calendars.push(Calendar {
        id: AT_RANGE,
        name: "Edge".into(),
        origin: Origin { account: 3, id: "edge".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: JUST_BEYOND,
        name: "Work".into(),
        origin: Origin { account: 3, id: "own".into(), ..Default::default() },
        ..Default::default()
    });
    let held =
        mb.add_event(Event { calendar: 0, origin: Origin { account: 3, id: "pf-1".into(), ..Default::default() }, ..Default::default() }).unwrap();
    mb.event_changes.push(crate::remote::EventChange {
        account: 3,
        kind: crate::remote::EventChangeKind::Update,
        event: held,
        remote: "pf-1".into(),
        base: Some(Box::new(Event {
            id: held,
            calendar: 0,
            origin: Origin { account: 3, id: "pf-1".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    let mirror = mb.calendars.iter().find(|c| c.origin.id == "pf-x").expect("the mirror stands");
    let work = mb.calendars.iter().find(|c| c.origin.id == "own").expect("the own calendar stands");
    assert!(mirror.id > 0 && mirror.id <= AT_RANGE, "the mirror got a number of its own: {}", mirror.id);
    assert!(work.id != mirror.id && work.id <= AT_RANGE, "and so did the calendar out of range");
    assert_eq!(mb.event(held).expect("the appointment stands").calendar, mirror.id, "it follows the mirror whose zero it shared");
    let change = mb.event_changes.iter().find(|c| c.event == held).expect("the queued edit stands");
    assert_eq!(change.base.as_deref().expect("with its saved copy").calendar, mirror.id, "and the saved copy with it");
}

/// A contact naming an account the stale public book doesn't belong to is not that book's cached
/// row: a damaged folder link says where it was saved, not whose it is — it stands while the
/// book's own contacts go. One that names neither account nor server item stands too and is
/// re-homed on this computer: the calendar purge's distinction, kept for contacts as well
/// (#1270, #1365 reviews; the unmarked one's fate turned in round 40).
#[test]
fn a_contact_naming_another_account_survives_a_stale_public_book() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: 2, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (A public book of account 1 nobody has picked: its row and cached rows go.)
    mb.contact_folders.push(ContactFolder { id: 50, account: 1, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    let own = mb.add_contact(Contact { folder: 50, origin: Origin { account: 1, id: "c-ada".into(), ..Default::default() }, ..Default::default() });
    let foreign =
        mb.add_contact(Contact { folder: 50, origin: Origin { account: 2, id: "c-bob".into(), ..Default::default() }, ..Default::default() });
    let unmarked = mb.add_contact(Contact { folder: 50, ..Default::default() });
    mb.repair();
    assert!(mb.contact(own).is_none(), "the book's own cached contact goes");
    let kept = mb.contact(unmarked).cloned().expect("and one naming no account stands for the lost-folder pass");
    assert_eq!(kept.folder, 0, "re-homed on this computer, not deleted with the stale book");
    assert!(mb.contact(foreign).is_some(), "Bob's contact is nobody's copy of Ada's book and stands");
}

/// An appointment naming another account is evidence it belongs to neither the removed mirror nor
/// any survivor: it stays for orphan recovery, while the mirror's own cached appointments and an
/// unaccounted copy that carries the server's name leave — as does a queued response whose saved
/// copy names the mirror without an owner, while one naming another account stays queued (#1270,
/// #1365 reviews). A copy with no server name at all is the mailbox's own work on a damaged
/// reference and stands for the orphan pass (#1270 review round 26).
#[test]
fn an_appointment_naming_another_account_survives_a_stale_mirror() {
    use crate::remote::EventChange;
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: 2, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 1, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let own =
        mb.add_event(Event { calendar: 46, origin: Origin { account: 1, id: "ev-1".into(), ..Default::default() }, ..Default::default() }).unwrap();
    let foreign =
        mb.add_event(Event { calendar: 46, origin: Origin { account: 2, id: "ev-2".into(), ..Default::default() }, ..Default::default() }).unwrap();
    let named_without_account =
        mb.add_event(Event { calendar: 46, origin: Origin { account: 0, id: "ev-old".into(), ..Default::default() }, ..Default::default() }).unwrap();
    mb.event_changes.push(EventChange {
        account: 1,
        event: 900,
        base: Some(Box::new(Event { id: 900, calendar: 46, ..Default::default() })),
        ..Default::default()
    });
    mb.event_changes.push(EventChange {
        account: 1,
        event: 901,
        base: Some(Box::new(Event {
            id: 901,
            calendar: 46,
            origin: Origin { account: 2, id: "ev-x".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.event(own).is_none(), "the mirror's cached appointment goes");
    assert!(mb.event(named_without_account).is_none(), "and an unaccounted copy that carries the server's name goes with the mirror");
    assert!(mb.event(foreign).is_some(), "Bob's appointment on Ada's damaged number is nobody's mirror row");
    assert!(mb.event_changes.iter().all(|c| c.event != 900), "Ada's own queued response goes with the mirror, ownerless base notwithstanding");
    assert!(mb.event_changes.iter().any(|c| c.event == 901), "a saved copy naming Bob's account stays somebody else's");
}

/// Two stale mirrors sharing a broken number still take their own cached appointments and an
/// unaccounted copy carrying the server's name, but an appointment naming a third account is
/// evidence it belongs to neither — it stays for orphan recovery. A copy with no server name at
/// all stands for the orphan pass (#1270 review, round 26).
#[test]
fn an_appointment_naming_a_third_account_survives_the_shared_bad_number_purge() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: 2, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    for (account, remote) in [(1u64, "pf-a"), (2u64, "pf-b")] {
        mb.calendars.push(Calendar {
            id: ALSO_OUT_OF_RANGE,
            name: "Shared".into(),
            group: PUBLIC_GROUP.into(),
            origin: Origin { account, id: remote.into(), ..Default::default() },
            ..Default::default()
        });
    }
    let ada = mb
        .add_event(Event {
            calendar: ALSO_OUT_OF_RANGE,
            origin: Origin { account: 1, id: "ev-a".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    let third = mb
        .add_event(Event {
            calendar: ALSO_OUT_OF_RANGE,
            origin: Origin { account: 3, id: "ev-c".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    let named_without_account = mb
        .add_event(Event {
            calendar: ALSO_OUT_OF_RANGE,
            origin: Origin { account: 0, id: "ev-old".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    mb.repair();
    assert!(mb.event(ada).is_none(), "a stale mirror's own cached appointment still goes");
    assert!(mb.event(named_without_account).is_none(), "and an unaccounted copy carrying the server's name with it");
    assert!(mb.event(third).is_some(), "an appointment naming a third account belongs to neither gone mirror");
}

/// A picked public book dropped for a damaged id takes its own cached contacts — but a contact
/// naming another account stands and is rehomed, not deleted (#1270, #1365 reviews).
#[test]
fn a_contact_naming_another_account_survives_a_dropped_picked_book() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: 2, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.contact_folders.push(ContactFolder {
        id: ALSO_OUT_OF_RANGE,
        account: 1,
        remote: "pf-book".into(),
        owner: FolderOwner::Public,
        ..Default::default()
    });
    let own = mb.add_contact(Contact {
        folder: ALSO_OUT_OF_RANGE,
        origin: Origin { account: 1, id: "c-ada".into(), ..Default::default() },
        ..Default::default()
    });
    let foreign = mb.add_contact(Contact {
        folder: ALSO_OUT_OF_RANGE,
        origin: Origin { account: 2, id: "c-bob".into(), ..Default::default() },
        ..Default::default()
    });
    mb.repair();
    assert!(mb.contact(own).is_none(), "the mirror's cached contact goes with the book");
    assert!(mb.contact(foreign).is_some(), "Bob's contact was only saved under Ada's damaged number");
}

/// The zero-number purge takes the account's queued responses whose saved copy names 0 without
/// an owner: with every zero-number mirror of the account gone, the rights check at send time
/// would find no read-only calendar to hold them back. A saved copy naming an account of its own
/// stays (#1365 review).
#[test]
fn an_ownerless_saved_base_goes_with_the_zero_mirror() {
    use crate::remote::{EventChange, EventCheck};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 0,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 1, id: "pf-zero".into(), ..Default::default() },
        ..Default::default()
    });
    let event =
        mb.add_event(Event { calendar: 0, origin: Origin { account: 1, id: "ev-1".into(), ..Default::default() }, ..Default::default() }).unwrap();
    mb.event_changes.push(EventChange {
        account: 1,
        event: 777,
        base: Some(Box::new(Event { id: 777, calendar: 0, ..Default::default() })),
        ..Default::default()
    });
    mb.event_changes.push(EventChange {
        account: 1,
        event: 778,
        base: Some(Box::new(Event {
            id: 778,
            calendar: 0,
            origin: Origin { account: 2, id: "ev-x".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.event_checks.push(EventCheck {
        account: 1,
        event: 779,
        kind: crate::remote::EventChangeKind::Delete,
        base: Some(Box::new(Event { id: 779, calendar: 0, ..Default::default() })),
        ..Default::default()
    });
    // (A check of something made, which only a damaged file gives a saved copy: it stays.)
    mb.event_checks.push(EventCheck {
        account: 1,
        event: 500,
        remote: "made-there".into(),
        base: Some(Box::new(Event { calendar: 0, origin: Origin { account: 1, ..Default::default() }, ..Default::default() })),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.event(event).is_none(), "the account's cached zero-number appointment goes");
    assert!(mb.event_changes.iter().all(|c| c.event != 777), "and its ownerless queued response with it");
    assert!(mb.event_changes.iter().any(|c| c.event == 778), "a saved copy naming another account stays");
    assert!(mb.event_checks.iter().all(|c| c.event != 779), "the check is held to the same rule");
    assert!(mb.event_checks.iter().any(|c| c.remote == "made-there"), "the copy's check stays: {:?}", mb.event_checks);
}

/// upload, where the rights check finds no calendar under 0 (#1365 review).
#[test]
fn a_queued_write_of_a_stale_mirror_under_zero_goes_before_it_is_renumbered() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 0,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let base = Event { calendar: 0, origin: Origin { account: 7, id: "e-9".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 90,
        remote: "e-9".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    // (The mailbox's own appointment under 0 names nobody's account and stays.)
    let own: Id = 91;
    mb.events.insert(own, std::sync::Arc::new(Event { id: own, calendar: 0, title: "Dentist".into(), ..Default::default() }));
    mb.repair();
    assert!(mb.calendars.iter().all(|c| !(c.group == PUBLIC_GROUP && c.origin.id == "pf-holidays")), "the stale mirror went");
    assert!(mb.event_changes.is_empty(), "its queued deletion went with it rather than wait under a number no calendar has");
    assert!(mb.event(own).is_some(), "and the mailbox's own appointment under 0 stands");
}
/// included. An ordinary calendar's edit of the same account waits as it stood (#1365 review).
#[test]
fn queued_writes_naming_a_number_only_stale_mirrors_shared_go_with_their_events() {
    use crate::remote::{EventChange, EventChangeKind, EventCheck};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (No pick on the account: both mirrors are stale, and both stand under the damaged
    // number — no later pass can tell whose a copy under it was.)
    for (name, remote) in [("Public Holidays", "pf-holidays"), ("Team days", "pf-team")] {
        mb.calendars.push(Calendar {
            id: ALSO_OUT_OF_RANGE,
            name: name.into(),
            group: PUBLIC_GROUP.into(),
            origin: Origin { account: 7, id: remote.into(), ..Default::default() },
            ..Default::default()
        });
    }
    mb.events.insert(
        90,
        std::sync::Arc::new(Event {
            id: 90,
            calendar: ALSO_OUT_OF_RANGE,
            title: "Holiday".into(),
            origin: Origin { account: 7, id: "e-9".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    let base = Event { calendar: ALSO_OUT_OF_RANGE, origin: Origin { account: 7, id: "e-9".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 90,
        remote: "e-9".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    // (A deletion confirmation with no event left: its saved copy is the only reference.)
    let checked = Event { calendar: ALSO_OUT_OF_RANGE, origin: Origin { account: 7, id: "e-11".into(), ..Default::default() }, ..Default::default() };
    mb.event_checks.push(EventCheck {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 91,
        remote: "e-11".into(),
        base: Some(Box::new(checked)),
        ..Default::default()
    });
    // (An ordinary calendar's edit of the same account: nobody's mirror, it waits as it stood.)
    mb.calendars.push(Calendar { id: 47, name: "Calendar".into(), ..Default::default() });
    let kept =
        mb.add_event(Event { calendar: 47, origin: Origin { account: 7, id: "e-3".into(), ..Default::default() }, ..Default::default() }).unwrap();
    let kept_base = Event { calendar: 47, origin: Origin { account: 7, id: "e-3".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Update,
        event: kept,
        remote: "e-3".into(),
        base: Some(Box::new(kept_base)),
        ..Default::default()
    });
    // (A check of something made, which only a damaged file gives a saved copy: it stays.)
    mb.event_checks.push(EventCheck {
        account: 7,
        event: 500,
        remote: "made-there".into(),
        base: Some(Box::new(Event { calendar: ALSO_OUT_OF_RANGE, origin: Origin { account: 7, ..Default::default() }, ..Default::default() })),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.events.values().all(|e| e.calendar != ALSO_OUT_OF_RANGE), "the cached events under the shared damaged number went");
    // (Gone, not filed away: an appointment that landed on the fallback calendar also leaves the
    // damaged number, and the queue assertions below would pass on the saved copies alone.)
    assert!(mb.event(90).is_none(), "the cached appointment was removed, not moved to another calendar");
    assert!(
        mb.event_changes.iter().all(|c| c.event != 90),
        "the queued write naming the shared number goes with them: {:?}",
        mb.event_changes.iter().map(|c| (c.account, c.event)).collect::<Vec<_>>()
    );
    assert!(mb.event_checks.iter().all(|c| c.event != 91), "and the confirmation whose only reference is its saved copy goes too");
    assert!(mb.event_changes.iter().any(|c| c.event == kept), "the ordinary calendar's edit stays queued");
    assert!(mb.event_checks.iter().any(|c| c.remote == "made-there"), "the copy's check stays: {:?}", mb.event_checks);
}

/// A queued deletion naming account 2, whose saved copy names account 2 too, stands while a
/// stale mirror of account 1 sat at the same calendar number: base and queue agreeing with each
/// other is not membership in the mirror's account — the deletion waits for account 2's own row
/// (#1270 review).
#[test]
fn a_queued_deletion_of_another_account_stands_when_a_removed_mirror_shares_its_number() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: 2, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 1, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.event_changes.push(EventChange {
        account: 2,
        kind: EventChangeKind::Delete,
        event: 900,
        remote: "ev-9".into(),
        base: Some(Box::new(Event {
            id: 900,
            calendar: 46,
            origin: Origin { account: 2, id: "ev-9".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.calendars.iter().all(|c| c.origin.id != "pf-holidays"), "the unpicked mirror went");
    assert_eq!(mb.event_changes.len(), 1, "Bob's pending deletion stands: the mirror never stood for his account");
}

/// An unpicked mirror and an ordinary calendar of one account saved under one damaged number: the
/// number is not only stale mirrors', so a queued deletion or check whose saved copy names it may
/// belong to the calendar that stays, and it waits — as the events under the number do
/// (#1270 review).
#[test]
fn a_surviving_calendar_sharing_a_damaged_number_keeps_its_queued_deletion() {
    use crate::remote::{EventChange, EventChangeKind, EventCheck};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: ALSO_OUT_OF_RANGE,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: ALSO_OUT_OF_RANGE,
        name: "Work".into(),
        origin: Origin { account: 7, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    let base = Event { calendar: ALSO_OUT_OF_RANGE, origin: Origin { account: 7, id: "e-9".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 90,
        remote: "e-9".into(),
        base: Some(Box::new(base.clone())),
        ..Default::default()
    });
    mb.event_checks.push(EventCheck {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 91,
        remote: "e-9".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.calendars.iter().any(|c| c.origin.id == "own-work"), "the ordinary calendar stands");
    assert!(mb.event_changes.iter().any(|c| c.event == 90), "its possible deletion waits: {:?}", mb.event_changes.len());
    assert_eq!(mb.event_checks.len(), 1, "and so does the confirmation");
}

/// A live event names its account as the repair just renumbered it. When two accounts swap
/// their numbers, reading that number through the rename again points at the other account's
/// mirrors and the change outlives the stale mirror it belonged to (#1270 review).
#[test]
fn a_stale_mirror_s_queued_change_goes_when_two_accounts_swap_numbers() {
    use crate::remote::{EventChange, EventChangeKind};
    const TOP: Id = 1 << 53;
    let mut mb = Mailbox::default();
    mb.folders.push(Folder { id: TOP, ..Default::default() });
    mb.accounts.push(Account { id: TOP + 2, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: TOP + 1, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: TOP + 2, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let event = mb
        .add_event(Event {
            calendar: 46,
            title: "Ascension".into(),
            origin: Origin { account: TOP + 2, id: "e-9".into(), ..Default::default() },
            ..Default::default()
        })
        .unwrap();
    // (No saved copy: only the live appointment can say whose the change is — the form that
    // reads the appointment's account, already renumbered, against the removed mirrors.)
    mb.event_changes.push(EventChange {
        account: TOP + 2,
        kind: EventChangeKind::Update,
        event,
        remote: "e-9".into(),
        base: None,
        ..Default::default()
    });
    mb.repair();
    let ids: Vec<Id> = mb.accounts.iter().map(|a| a.id).collect();
    assert!(ids.iter().all(|a| *a < TOP), "both accounts got numbers no account of the file had: {ids:?}");
    assert!(mb.calendar(46).is_none(), "the unpicked mirror goes");
    assert!(mb.event(event).is_none(), "its cached appointment with it");
    assert!(
        mb.event_changes.iter().all(|c| c.event != event),
        "and its queued change: {:?}",
        mb.event_changes.iter().map(|c| (c.account, c.event)).collect::<Vec<_>>()
    );
}

/// A mirror saved as 0 for account 7 is the only calendar the number can mean for that account:
/// a queued deletion's saved copy under 0 that names no account follows it to its new number,
/// as one naming account 7 does (#1270 review).
#[test]
fn an_ownerless_saved_copy_under_zero_follows_the_mirror_s_new_number() {
    use crate::remote::{EventChange, EventChangeKind, EventCheck};
    let mut mb = Mailbox::default();
    let mut account = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Public Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(account);
    mb.calendars.push(Calendar {
        id: 0,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let base = Event { calendar: 0, origin: Origin { id: "e-9".into(), ..Default::default() }, ..Default::default() };
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 90,
        remote: "e-9".into(),
        base: Some(Box::new(base.clone())),
        ..Default::default()
    });
    mb.event_checks.push(EventCheck {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 91,
        remote: "e-9".into(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    let mirror = mb.calendars.iter().find(|c| c.origin.id == "pf-holidays").expect("the picked mirror stands");
    assert_ne!(mirror.id, 0, "the mirror moved off the local appointments' number");
    let change = mb.event_changes.iter().find(|c| c.event == 90).expect("the queued deletion waits on");
    assert_eq!(change.base.as_ref().expect("its saved copy").calendar, mirror.id, "and its saved copy follows the mirror");
    let check = mb.event_checks.iter().find(|c| c.event == 91).expect("the confirmation waits on");
    assert_eq!(check.base.as_ref().expect("its saved copy").calendar, mirror.id, "so does the check's");
}

/// A saved deletion for a picked public book survives the repair as a record nobody can send:
/// the book is read-only, upload skips it, and it would hold a place under the cap for good. An
/// ordinary book's change stays, read-only for the moment or not (#1270 review).
#[test]
fn a_saved_deletion_of_a_picked_public_book_goes_and_an_ordinary_books_stays() {
    use crate::contact_sync::{ContactChange, ContactChangeKind, ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    let mut account = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    account.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Phones".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(account);
    mb.contact_folders.push(ContactFolder { id: 50, account: 1, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: 51, account: 1, remote: "books/ada".into(), owner: FolderOwner::Own, ..Default::default() });
    let deletion = |folder: Id| ContactChange {
        account: 1,
        kind: ContactChangeKind::Delete,
        contact: 700,
        folder,
        remote: "c-1".into(),
        base: Some(Box::new(Contact { folder, origin: Origin { account: 1, id: "c-1".into(), ..Default::default() }, ..Default::default() })),
        ..Default::default()
    };
    mb.contact_changes.push(deletion(50));
    mb.contact_changes.push(deletion(51));
    mb.repair();
    let folders: Vec<Id> = mb.contact_changes.iter().map(|c| c.folder).collect();
    assert_eq!(folders, [51], "only the ordinary book's deletion stays: {folders:?}");
}

/// Two accounts swap numbers under the repair: a deletion of the account that took the other's
/// old number, whose saved copy points at a calendar number the other account's stale mirror
/// holds, was renamed with its account already — it is read as it stands, and waits; the other
/// account's own deletion for its stale mirror goes with it (#1270 review).
#[test]
fn a_swapped_accounts_ordinary_deletion_waits_while_the_stale_mirror_s_goes() {
    use crate::remote::{EventChange, EventChangeKind};
    const TOP: Id = 1 << 53;
    let mut mb = Mailbox::default();
    mb.folders.push(Folder { id: TOP, ..Default::default() });
    mb.accounts.push(Account { id: TOP + 2, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: TOP + 1, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (Ada's stale mirror: no pick on her account.)
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: TOP + 2, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let deletion = |account: Id, event: Id, remote: &str| EventChange {
        account,
        kind: EventChangeKind::Delete,
        event,
        remote: remote.into(),
        base: Some(Box::new(Event { calendar: 46, origin: Origin { account, id: remote.into(), ..Default::default() }, ..Default::default() })),
        ..Default::default()
    };
    mb.event_changes.push(deletion(TOP + 2, 800, "ev-ada"));
    mb.event_changes.push(deletion(TOP + 1, 801, "ev-bob"));
    mb.repair();
    let ids: Vec<Id> = mb.accounts.iter().map(|a| a.id).collect();
    assert!(ids.iter().all(|a| *a < TOP), "both accounts got numbers no account of the file had: {ids:?}");
    let remotes: Vec<&str> = mb.event_changes.iter().map(|c| c.remote.as_str()).collect();
    assert_eq!(remotes, ["ev-bob"], "Bob's deletion waits and Ada's goes with her mirror: {remotes:?}");
}

/// A live event that repair gave the id an absent event's deletion waits for is no evidence about
/// that deletion: its server name says it is another event (#1270 review).
#[test]
fn an_event_keyed_anew_by_the_repair_discards_no_unrelated_deletion() {
    use crate::remote::{EventChange, EventChangeKind};
    const TOP: Id = 1 << 53;
    let mut mb = Mailbox::default();
    mb.folders.push(Folder { id: TOP, ..Default::default() });
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (A stale mirror of the account, with a cached event saved under an id out of range.)
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 47,
        name: "Work".into(),
        origin: Origin { account: 7, id: "own-work".into(), ..Default::default() },
        ..Default::default()
    });
    mb.events.insert(
        TOP + 7,
        std::sync::Arc::new(Event {
            id: TOP + 7,
            calendar: 46,
            title: "Ascension".into(),
            origin: Origin { account: 7, id: "ev-mirror".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    // (An ordinary deletion for an event that isn't here, under the id the repair hands out first.)
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Delete,
        event: TOP + 1,
        remote: "ev-ordinary".into(),
        base: Some(Box::new(Event {
            calendar: 47,
            origin: Origin { account: 7, id: "ev-ordinary".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.events.values().all(|e| e.origin.id != "ev-mirror"), "the stale mirror's event went with it");
    assert!(mb.event_changes.iter().any(|c| c.remote == "ev-ordinary"), "the ordinary deletion waits on");
}

/// A stale mirror and a picked mirror of two accounts share one damaged calendar number: each
/// gets a number of its own, and the events follow by the account they name — the stale mirror's
/// goes with it, the picked one's follows its calendar (#1270 review).
#[test]
fn events_follow_their_own_mirror_when_two_accounts_share_a_damaged_number() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    let mut bob = Account { id: 8, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    bob.opened_public.push(PublicFolder { id: "pf-b".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(bob);
    for (account, remote) in [(7, "pf-a"), (8, "pf-b")] {
        mb.calendars.push(Calendar {
            id: ALSO_OUT_OF_RANGE,
            name: remote.into(),
            group: PUBLIC_GROUP.into(),
            origin: Origin { account, id: remote.into(), ..Default::default() },
            ..Default::default()
        });
    }
    let event = |account: Id, id: &str| Event {
        calendar: ALSO_OUT_OF_RANGE,
        origin: Origin { account, id: id.into(), ..Default::default() },
        ..Default::default()
    };
    let stale = mb.add_event(event(7, "ev-7")).unwrap();
    let picked = mb.add_event(event(8, "ev-8")).unwrap();
    mb.repair();
    let mirror = mb.calendars.iter().find(|c| c.origin.id == "pf-b").expect("the picked mirror stands");
    assert_ne!(mirror.id, ALSO_OUT_OF_RANGE, "it has a number of its own now");
    assert!(mb.calendars.iter().all(|c| c.origin.id != "pf-a"), "the stale mirror went");
    assert!(mb.event(stale).is_none(), "and its cached event with it");
    assert_eq!(mb.event(picked).map(|e| e.calendar), Some(mirror.id), "the picked mirror's event follows its calendar");
}

/// A mirror saved under calendar 0 for an account number two accounts share has no owner the
/// repair can name: its events under 0 are not attached to it, and stay for the recovery
/// (#1270 review).
#[test]
fn a_zero_mirror_of_an_ambiguous_account_takes_no_events() {
    let mut mb = Mailbox::default();
    for email in ["ada@example.org", "bob@example.org"] {
        mb.accounts.push(Account { id: OUT_OF_RANGE, email: email.into(), kind: AccountKind::Exchange, ..Default::default() });
    }
    mb.calendars.push(Calendar {
        id: 0,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let cached = mb
        .add_event(Event { calendar: 0, origin: Origin { account: OUT_OF_RANGE, id: "e-9".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    mb.repair();
    let mirror = mb.calendars.iter().find(|c| c.origin.id == "pf-holidays").map(|c| c.id);
    let event = mb.event(cached).expect("the event stands for the recovery");
    assert_ne!(Some(event.calendar), mirror, "no owner can be named: it isn't attached to the mirror");
}

/// An unpicked public calendar shares its number with another account's editable calendar, and a
/// third account's appointment keeps the number from splitting: the mirror's row goes, and the
/// deletion and the deletion check it saved go with it. The row surviving under the number belongs
/// to another account and can't own the record — kept, the deletion would ride on to a later
/// upload the rights check no longer stops, and a read of that other calendar could never confirm
/// the check (#1270 review).
#[test]
fn a_removed_mirrors_saved_records_leave_though_another_account_survives_under_its_number() {
    use crate::remote::{EventChange, EventChangeKind, EventCheck};
    let mut mb = Mailbox::default();
    for (id, email) in [(7, "ada@example.org"), (8, "bob@example.org"), (9, "cy@example.org")] {
        mb.accounts.push(Account { id, email: email.into(), kind: AccountKind::Exchange, ..Default::default() });
    }
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Work".into(),
        origin: Origin { account: 8, id: "own-work".into(), ..Default::default() },
        rights: crate::Rights::Edit,
        ..Default::default()
    });
    let event =
        |account: Id, remote: &str| Event { calendar: 46, origin: Origin { account, id: remote.into(), ..Default::default() }, ..Default::default() };
    let hers = mb.add_event(event(7, "ev-ada")).unwrap();
    // (The third account's appointment under the number: the split can't tell the two calendars
    // apart, so the number stands with Bob's row.)
    let third = mb.add_event(event(9, "ev-cy")).unwrap();
    mb.event_changes.push(EventChange {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 0,
        remote: "ev-gone".into(),
        base: Some(Box::new(Event { calendar: 46, origin: Origin { account: 7, id: "ev-gone".into(), ..Default::default() }, ..Default::default() })),
        ..Default::default()
    });
    mb.event_checks.push(EventCheck {
        account: 7,
        kind: EventChangeKind::Delete,
        event: 0,
        remote: "ev-gone".into(),
        base: Some(Box::new(Event { calendar: 46, origin: Origin { account: 7, id: "ev-gone".into(), ..Default::default() }, ..Default::default() })),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.event(hers).is_none(), "the mirror's own cached event goes with it");
    assert!(mb.event(third).is_some(), "the third account's appointment stays");
    assert!(!mb.event_changes.iter().any(|c| c.remote == "ev-gone"), "the mirror's saved deletion goes with it: {:?}", mb.event_changes);
    assert!(mb.event_checks.is_empty(), "and so does the deletion check it saved: {:?}", mb.event_checks);
}

/// A renumbered account brings its new number to its picked public book. The folder repair drops
/// that book for a damaged id, and a contact saved under the number only the rename made the
/// book's must not go with it — nothing in the file says that number was ever the book's owner.
/// The mirror's own row, renamed with the account, goes with the book as always (#1270 review).
#[test]
fn a_dropped_picked_book_leaves_the_contact_that_names_the_numbers_former_holder() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    use std::sync::Arc;
    let mut mb = Mailbox::default();
    // (Bring the number the mailbox hands out next to 8: replacing Ada's damaged number makes 8
    // the book's — a number no account of the file ever held.)
    for _ in 0..7 {
        mb.alloc_id();
    }
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    mb.contact_folders.push(ContactFolder {
        id: OUT_OF_RANGE,
        account: OUT_OF_RANGE,
        remote: "pf-book".into(),
        owner: FolderOwner::Public,
        ..Default::default()
    });
    // (Rows saved under the book's damaged number, their ids given by hand to stay below the
    // number the mailbox hands out next. Ada's own row follows her rename and goes with the
    // book; the second names the number only the rename made the book's, and the third names a
    // number the file gave to nobody at all.)
    mb.contacts.insert(
        5,
        Arc::new(Contact { folder: OUT_OF_RANGE, origin: Origin { account: 8, id: "p-eight".into(), ..Default::default() }, ..Default::default() }),
    );
    mb.contacts.insert(
        6,
        Arc::new(Contact {
            folder: OUT_OF_RANGE,
            origin: Origin { account: OUT_OF_RANGE, id: "p-ada".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    mb.contacts.insert(
        7,
        Arc::new(Contact { folder: OUT_OF_RANGE, origin: Origin { account: 99, id: "p-none".into(), ..Default::default() }, ..Default::default() }),
    );
    mb.repair();
    assert!(mb.contact(6).is_none(), "Ada's own cached contact goes with the dropped book");
    let kept = mb.contact(5).expect("the contact naming the number only the rename made the book's is kept apart");
    assert_eq!(kept.folder, 0, "it stays on this computer for the recovery");
    let stray = mb.contact(7).expect("a contact naming a number the file gave no account is nobody's mirror row");
    assert_eq!(stray.folder, 0, "and it too is kept, not taken for the mirror's");
}

/// Two stale public books share one number, and the renumber could not hand either book's rows
/// over. The contact saved under the number Ada abandoned is still her mirror's row — the purge
/// reads it through her rename and it goes with her stale book, exactly as the one naming Bob's
/// own number goes with his; only a row naming a number nobody holds stays (#1270 review).
#[test]
fn stale_books_under_one_shared_number_claim_their_rows_by_the_original_numbers() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-keep".into(), name: "Kept".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: 8, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (A book Ada still keeps: it moves with her rename, so the contacts that stay at their
    // number are marked as left behind.)
    mb.contact_folders.push(ContactFolder {
        id: 70,
        account: OUT_OF_RANGE,
        remote: "pf-keep".into(),
        owner: FolderOwner::Public,
        ..Default::default()
    });
    // (Two stale books under one number: only the original numbers tell whose row was saved
    // under it.)
    mb.contact_folders.push(ContactFolder {
        id: 60,
        account: OUT_OF_RANGE,
        remote: "pf-ada".into(),
        owner: FolderOwner::Public,
        ..Default::default()
    });
    mb.contact_folders.push(ContactFolder { id: 60, account: 8, remote: "pf-bob".into(), owner: FolderOwner::Public, ..Default::default() });
    let hers = mb.add_contact(Contact {
        folder: 60,
        origin: Origin { account: OUT_OF_RANGE, id: "p-ada".into(), ..Default::default() },
        ..Default::default()
    });
    let his = mb.add_contact(Contact { folder: 60, origin: Origin { account: 8, id: "p-bob".into(), ..Default::default() }, ..Default::default() });
    // (A row naming a number the file gave to no account at all.)
    let stray =
        mb.add_contact(Contact { folder: 60, origin: Origin { account: 99, id: "p-none".into(), ..Default::default() }, ..Default::default() });
    mb.repair();
    assert!(
        mb.contact(hers).is_none(),
        "the row saved under the number Ada abandoned is still hers: the purge reads it through her rename and it goes with her stale book"
    );
    assert!(mb.contact(his).is_none(), "and the row naming Bob's number goes with Bob's stale book");
    let stray = mb.contact(stray).expect("a row naming a number nobody holds is nobody's mirror row");
    assert_eq!(stray.folder, 0, "it stays on this computer for the recovery");
}

/// A picked mirror shares its number with another account's calendar, and one appointment under
/// the number names the number only this repair's renumbering gave the mirror — the file gave
/// that number to no account at all. The account renumber kept such an appointment apart: it is
/// no ownership evidence and is not moved onto the mirror's fresh number — filed there, closing
/// the pick would delete an appointment that was never the mirror's. The events that can be
/// placed go on splitting the rows (#1270 review).
#[test]
fn a_kept_apart_event_is_no_evidence_and_stays_off_the_mirrors_fresh_number() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: 5, email: "cy@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Other".into(),
        origin: Origin { account: 5, id: "own-other".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let hers = mb
        .add_event(Event { calendar: 46, origin: Origin { account: OUT_OF_RANGE, id: "ev-ada".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    // (An appointment saved on the shared number under 47 — the number the mailbox hands out
    // next once the calendar under 46 is counted, which replacing Ada's damaged number gives to
    // the mirror. No account of the file ever held it, so the renumber can't resolve the row,
    // and it stays apart from the mirror.)
    let his = mb
        .add_event(Event { calendar: 46, origin: Origin { account: 47, id: "ev-none".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    mb.repair();
    let mirror = mb.calendars.iter().find(|c| c.group == PUBLIC_GROUP).expect("the picked mirror stands");
    assert_ne!(mirror.id, 46, "the told-apart split moved the mirror off the shared number");
    assert_eq!(mb.event(hers).expect("the mirror's own appointment follows it").calendar, mirror.id);
    let kept = mb.event(his).expect("the kept-apart appointment stands");
    assert_eq!(kept.calendar, 46, "the kept-apart appointment was not filed onto the mirror's new number");
    assert_eq!(kept.origin.account, 47, "and it still names the number only the rename made the mirror's");
}

/// The same two stale books under one number, but Ada keeps no book of her own: no book number
/// changed hands at all, and the marking of rows the renumber left behind must not wait for one.
/// Her cached row still names the abandoned number, the purge still reads it through her rename,
/// and it goes with her stale book exactly as before (#1270 review).
#[test]
fn stale_books_under_one_shared_number_claim_their_rows_without_a_book_that_moved() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: 8, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.contact_folders.push(ContactFolder {
        id: 60,
        account: OUT_OF_RANGE,
        remote: "pf-ada".into(),
        owner: FolderOwner::Public,
        ..Default::default()
    });
    mb.contact_folders.push(ContactFolder { id: 60, account: 8, remote: "pf-bob".into(), owner: FolderOwner::Public, ..Default::default() });
    let hers = mb.add_contact(Contact {
        folder: 60,
        origin: Origin { account: OUT_OF_RANGE, id: "p-ada".into(), ..Default::default() },
        ..Default::default()
    });
    let his = mb.add_contact(Contact { folder: 60, origin: Origin { account: 8, id: "p-bob".into(), ..Default::default() }, ..Default::default() });
    // (A row naming a number the file gave to no account at all.)
    let stray =
        mb.add_contact(Contact { folder: 60, origin: Origin { account: 99, id: "p-none".into(), ..Default::default() }, ..Default::default() });
    mb.repair();
    assert!(
        mb.contact(hers).is_none(),
        "the row naming the number Ada abandoned is still hers: the marking doesn't wait for a book number to change hands"
    );
    assert!(mb.contact(his).is_none(), "and the row naming Bob's number goes with Bob's stale book");
    let stray = mb.contact(stray).expect("a row naming a number nobody holds is nobody's mirror row");
    assert_eq!(stray.folder, 0, "it stays on this computer for the recovery");
}

/// A stale public book shares its number with another account's own book. The own book stands and
/// keeps its own rows; the stale pick's cached row must not be left waiting under that number —
/// the folder repair would file it into the other account's book, out of reach of its own sync.
/// The row goes with the stale pick it was read through (#1270 review).
#[test]
fn a_stale_book_over_another_account_s_own_book_takes_its_row_and_not_its_place() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: 8, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (Bob's own book stands under the number; only Ada's public pick is stale.)
    mb.contact_folders.push(ContactFolder { id: 60, account: 8, remote: "books/bob".into(), owner: FolderOwner::Own, ..Default::default() });
    mb.contact_folders.push(ContactFolder {
        id: 60,
        account: OUT_OF_RANGE,
        remote: "pf-ada".into(),
        owner: FolderOwner::Public,
        ..Default::default()
    });
    let hers = mb.add_contact(Contact {
        folder: 60,
        origin: Origin { account: OUT_OF_RANGE, id: "p-ada".into(), ..Default::default() },
        ..Default::default()
    });
    let his = mb.add_contact(Contact { folder: 60, origin: Origin { account: 8, id: "p-bob".into(), ..Default::default() }, ..Default::default() });
    mb.repair();
    assert!(mb.contact(hers).is_none(), "Ada's row goes with her stale pick: Bob's own book is no place for it to wait in");
    let his = mb.contact(his).expect("Bob's row names an account the gone number never stood for");
    assert_eq!(his.folder, 60, "and it stays in Bob's own book");
    assert!(mb.contact_folders.iter().any(|f| f.id == 60 && f.account == 8), "Bob's own book stands");
}

/// The same shared number with the mirror row saved first: the told-apart split must still move
/// the mirror and let the ordinary row keep the number. An appointment whose owner the split
/// couldn't settle stays under the number it was saved, and only an ordinary calendar's number
/// outlives the closing of a pick — on the mirror, the next closing would orphan it (#1270
/// review).
#[test]
fn an_ordinary_row_keeps_a_shared_number_saved_behind_its_mirror() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: 5, email: "cy@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (The mirror saved first this time: the order the file happens to save the rows in must not
    // decide which calendar the unresolved appointment is left on.)
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Other".into(),
        origin: Origin { account: 5, id: "own-other".into(), ..Default::default() },
        ..Default::default()
    });
    let hers = mb
        .add_event(Event { calendar: 46, origin: Origin { account: OUT_OF_RANGE, id: "ev-ada".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    // (An appointment saved on the shared number under 47 — the number the mailbox hands out
    // next, which replacing Ada's damaged number gives to her account. No account of the file
    // ever held it, so the renumber can't resolve the row, and it stays apart.)
    let his = mb
        .add_event(Event { calendar: 46, origin: Origin { account: 47, id: "ev-none".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    mb.repair();
    let mirror = mb.calendars.iter().find(|c| c.group == PUBLIC_GROUP).expect("the picked mirror stands");
    assert_ne!(mirror.id, 46, "the told-apart split moved the mirror off the shared number even though its row was saved first");
    let ordinary = mb.calendar(46).expect("a row still stands under the shared number");
    assert_ne!(ordinary.group, PUBLIC_GROUP, "the ordinary row took the number, not the mirror");
    assert_eq!(mb.event(hers).expect("the mirror's own appointment follows it").calendar, mirror.id);
    let kept = mb.event(his).expect("the kept-apart appointment stands");
    assert_eq!(kept.calendar, 46, "the kept-apart appointment stays on the row whose number outlives a pick's closing");
}

/// Two picked address books saved under one out-of-range folder number: the folder repair
/// refuses both rows, and the shared number may not protect a cached row whose own account and
/// folder id together identify whose mirror it was. Orphan recovery would otherwise hand it to
/// **On this computer**, where closing the pick no longer reaches it. Ownerless rows under the
/// shared number keep the conservative rule (#1270 review round 20).
#[test]
fn two_books_refused_under_one_number_still_claim_their_identified_rows() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    for (id, email, remote) in [(7u64, "ada@example.org", "pf-x"), (8, "bob@example.org", "pf-y")] {
        let mut a = Account { id, email: email.into(), kind: AccountKind::Exchange, ..Default::default() };
        a.opened_public.push(PublicFolder { id: remote.into(), name: "Book".into(), kind: PublicFolderKind::Contacts });
        mb.accounts.push(a);
    }
    mb.contact_folders.push(ContactFolder { id: OUT_OF_RANGE, account: 7, remote: "pf-x".into(), owner: FolderOwner::Public, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: OUT_OF_RANGE, account: 8, remote: "pf-y".into(), owner: FolderOwner::Public, ..Default::default() });
    let ada_row = mb.add_contact(Contact {
        folder: OUT_OF_RANGE,
        origin: Origin { account: 7, id: "p-ada".into(), ..Default::default() },
        ..Default::default()
    });
    let no_owner =
        mb.add_contact(Contact { folder: OUT_OF_RANGE, origin: Origin { id: "p-lost".into(), ..Default::default() }, ..Default::default() });
    let stray = mb.add_contact(Contact {
        folder: OUT_OF_RANGE,
        origin: Origin { account: 99, id: "p-none".into(), ..Default::default() },
        ..Default::default()
    });
    mb.repair();
    assert!(mb.contact_folders.iter().all(|f| f.remote != "pf-x" && f.remote != "pf-y"), "both refused rows are gone");
    assert!(mb.contact(ada_row).is_none(), "the row whose account and folder id name Ada's mirror goes with her refused book");
    let kept = mb.contact(no_owner).expect("an ownerless row under a number two books share stays for the recovery");
    assert_eq!(kept.folder, 0, "it waits on this computer, where no pick can strand it");
    assert!(mb.contact(stray).is_some(), "and a row naming a number nobody holds stands too");
}

/// Ada's account renumber takes a number the file gave to no account. Her picked book loses its
/// shared number to Bob's own book and is dropped — no book number changed hands, so a cached
/// row saved under her book's number and the number only the rename created read as nobody's,
/// and both purges could delete it. The row must be held apart; the identifiable row of her
/// book, naming her original number in the file, still goes with it (#1270 review round 20).
#[test]
fn a_renumbered_account_holds_conflicting_rows_even_when_its_book_loses_the_number() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-ada".into(), name: "Ada's book".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: 2, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.contact_folders.push(ContactFolder {
        id: 60,
        account: 2,
        name: "Bob".into(),
        remote: "bob-book".into(),
        writable: true,
        owner: FolderOwner::Own,
        ..Default::default()
    });
    mb.contact_folders.push(ContactFolder {
        id: 60,
        account: OUT_OF_RANGE,
        remote: "pf-ada".into(),
        owner: FolderOwner::Public,
        ..Default::default()
    });
    let ada_row = mb.add_contact(Contact {
        folder: 60,
        origin: Origin { account: OUT_OF_RANGE, id: "p-ada".into(), ..Default::default() },
        ..Default::default()
    });
    let bob_row =
        mb.add_contact(Contact { folder: 60, origin: Origin { account: 2, id: "p-bob".into(), ..Default::default() }, ..Default::default() });
    // (The number above the books under 60, named by the row alone: the renumber passes it over.)
    let fresh: Id = 61;
    let saved =
        mb.add_contact(Contact { folder: 60, origin: Origin { account: fresh, id: "p-new".into(), ..Default::default() }, ..Default::default() });
    mb.repair();
    let ada = mb.accounts.iter().find(|a| a.email == "ada@example.org").unwrap().id;
    assert!(ada > fresh, "no account gets a number the file names");
    assert!(mb.contact_folders.iter().any(|f| f.remote == "bob-book"), "Bob's own book stands");
    assert!(mb.contact_folders.iter().all(|f| f.remote != "pf-ada"), "Ada's book lost the shared number and went");
    assert!(mb.contact(ada_row).is_none(), "the row naming Ada's original number is still hers: it goes with her stale book");
    assert!(mb.contact(bob_row).is_some(), "Bob's own row stands in his book");
    assert!(mb.contact(saved).is_some(), "a row saved under the book's number and a number no account had is held apart: neither purge takes it");
}

/// Two picked public mirrors share one local number and no ordinary calendar can keep it: the
/// split moves the mirrors apart, but an appointment the split holds back stays on the shared
/// number — under one of the mirrors — and closing that pick would delete an appointment the
/// repair could never answer for. Such appointments move to a calendar of their own; the
/// appointments that can be placed still follow their mirrors (#1270 review round 20).
#[test]
fn an_appointment_no_mirror_can_answer_for_moves_off_both_mirrors() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    let mut cy = Account { id: 5, email: "cy@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    cy.opened_public.push(PublicFolder { id: "pf-other".into(), name: "Other".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(cy);
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Other".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 5, id: "pf-other".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let hers = mb
        .add_event(Event { calendar: 46, origin: Origin { account: OUT_OF_RANGE, id: "ev-ada".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    // (Saved on the shared number under 47, a number no account of the file holds. A repair hands
    // out none the file names, so no account gets it.)
    let held = mb
        .add_event(Event { calendar: 46, origin: Origin { account: 47, id: "ev-none".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    // (And under that number a deletion of it that still waits, one that went, and another's.)
    let base = |id: &str| {
        Some(Box::new(Event {
            calendar: 40,
            origin: Origin { account: 47, id: id.into(), change_key: "ck".into(), ..Default::default() },
            ..Default::default()
        }))
    };
    mb.calendars.push(Calendar {
        id: 40,
        name: "Calendar".into(),
        origin: Origin { account: OUT_OF_RANGE, ..Default::default() },
        ..Default::default()
    });
    for (event, remote) in [(held, "ev-none"), (900, "ev-gone")] {
        mb.event_changes.push(crate::remote::EventChange {
            account: 47,
            kind: crate::remote::EventChangeKind::Delete,
            event,
            remote: remote.into(),
            base: base(remote),
            ..Default::default()
        });
        mb.event_checks.push(crate::remote::EventCheck {
            account: 47,
            kind: crate::remote::EventChangeKind::Delete,
            event,
            remote: remote.into(),
            ..Default::default()
        });
    }
    // (And it is the copy of an appointment moved here from Cy's account: the original's deletion
    // waits to see the copy there.)
    let original = Event {
        calendar: 41,
        origin: Origin { account: 5, id: "ev-original".into(), change_key: "ck".into(), ..Default::default() },
        ..Default::default()
    };
    mb.calendars.push(Calendar { id: 41, name: "Calendar".into(), origin: Origin { account: 5, ..Default::default() }, ..Default::default() });
    mb.event_changes.push(crate::remote::EventChange {
        account: 5,
        kind: crate::remote::EventChangeKind::Delete,
        event: 901,
        remote: "ev-original".into(),
        base: Some(Box::new(original)),
        moved: "ev-none".into(),
        copy_account: 47,
        ..Default::default()
    });
    // (And a new one in Cy's calendar, not sent yet, is to take its place.)
    let new = mb.add_event(Event { calendar: 41, origin: Origin { account: 5, ..Default::default() }, ..Default::default() }).unwrap();
    mb.event_changes.push(crate::remote::EventChange {
        account: 5,
        kind: crate::remote::EventChangeKind::Create,
        event: new,
        token: "t-1".into(),
        replaces: "ev-none".into(),
        base: base("ev-none"),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.accounts.iter().all(|a| a.id != 47), "no account gets the number the appointment names");
    // (So whatever still waits for it is asked of no account's server.)
    assert!(mb.event_changes.iter().all(|c| c.remote != "ev-none" || c.account == 47), "nothing of it went over to an account");
    assert!(mb.event_checks.iter().all(|c| c.remote != "ev-none" || c.account == 47));
    let create = mb.event_changes.iter().find(|c| c.event == new).expect("the new appointment still goes up");
    assert!(create.base.as_ref().is_none_or(|b| b.origin.account == 47), "and what it would replace is nobody's here: {create:?}");
    assert!(mb.event_changes.iter().any(|c| c.remote == "ev-gone"), "another's deletion is left alone");
    let mirrors: Vec<Id> = mb.calendars.iter().filter(|c| c.group == PUBLIC_GROUP).map(|c| c.id).collect();
    assert_eq!(mirrors.len(), 2, "both mirrors stand");
    assert_ne!(mirrors[0], mirrors[1], "the told-apart split moved them off the shared number");
    let ada_id = mb.accounts.iter().find(|a| a.email == "ada@example.org").unwrap().id;
    let ada_mirror = mb.calendars.iter().find(|c| c.group == PUBLIC_GROUP && c.origin.account == ada_id).expect("Ada's mirror stands").id;
    assert_eq!(mb.event(hers).expect("Ada's appointment follows her mirror").calendar, ada_mirror);
    let held = mb.event(held).expect("the held-back appointment stands");
    assert_ne!(ada_id, 47);
    assert_eq!(held.origin.account, 47, "it isn't taken for hers (CodeRabbit on #3184): {:?}", held.origin);
    let home = mb.calendars.iter().find(|c| c.id == held.calendar).expect("its calendar stands");
    assert_ne!(home.group, PUBLIC_GROUP, "the appointment no mirror could answer for stays off both mirrors: {:?}", home.group);
    assert_eq!(home.origin.account, 0, "and its calendar belongs to no account's folder");
}

/// A queued deletion from another account that names the stale mirror's cached row by number and
/// by server id: a local event number and a server item id are two accounts' marks, not one's
/// word — the deletion answers for its own account, and waits for its own calendar to speak.
/// The stale purge speaks where a number out of range stands under two unpicked mirrors — the
/// shape that sends the mirror's cached events out of the file (#1270 review round 21).
#[test]
fn a_queued_deletion_of_another_account_waits_out_the_stale_mirror_purge() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: 8, email: "bob@example.org".into(), ..Default::default() });
    // (No pick: both mirrors are stale, and every calendar under the shared out-of-range number
    // is one the repair removes — that's the shape whose cached events the purge sends out.)
    for pf in ["pf-holidays", "pf-second"] {
        mb.calendars.push(Calendar {
            id: OUT_OF_RANGE,
            name: "Public Holidays".into(),
            group: PUBLIC_GROUP.into(),
            origin: Origin { account: 7, id: pf.into(), ..Default::default() },
            ..Default::default()
        });
    }
    let event = mb
        .add_event(Event { calendar: OUT_OF_RANGE, origin: Origin { account: 7, id: "e-9".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    // (Bob's own deletion: his account's queue and his own item — by coincidence under the same
    // server id and the number the mirror's copy stands at.)
    mb.event_changes.push(EventChange { account: 8, kind: EventChangeKind::Delete, event, remote: "e-9".into(), ..Default::default() });
    mb.repair();
    assert!(mb.event(event).is_none(), "the stale mirror's cached copy goes");
    assert!(
        mb.event_changes.iter().any(|c| c.account == 8 && c.event == event),
        "Bob's deletion is not the mirror's own: the account it names answers for neither: {:?}",
        mb.event_changes.iter().map(|c| (c.account, c.event)).collect::<Vec<_>>()
    );
}

/// The same for the mirror saved under 0 — the number of the appointments kept on this computer:
/// the account the queue carries is the only mark a record under 0 has, and it answers for the
/// queue's own account, not for the mirror's (#1270 review round 21).
#[test]
fn a_queued_deletion_of_another_account_waits_out_the_zero_mirror_purge() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: 8, email: "bob@example.org".into(), ..Default::default() });
    // (The unpicked mirror under 0: every calendar account 7 stands under 0 with is one the
    // repair removes, and its cached appointments under 0 go with it.)
    mb.calendars.push(Calendar {
        id: 0,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let event =
        mb.add_event(Event { calendar: 0, origin: Origin { account: 7, id: "e-9".into(), ..Default::default() }, ..Default::default() }).unwrap();
    mb.event_changes.push(EventChange { account: 8, kind: EventChangeKind::Delete, event, remote: "e-9".into(), ..Default::default() });
    mb.repair();
    assert!(mb.event(event).is_none(), "the mirror's appointment under 0 goes with it");
    assert!(
        mb.event_changes.iter().any(|c| c.account == 8 && c.event == event),
        "Bob's deletion under 0 is no mirror's word on his account: {:?}",
        mb.event_changes.iter().map(|c| (c.account, c.event)).collect::<Vec<_>>()
    );
}

/// Two picked mirrors of two accounts share a local number and the mailbox's own appointment
/// names it too: the appointment recovers onto an ordinary calendar of its own — a mirror's
/// number does not outlive the closing of a pick, and closing the second mirror used to delete
/// an appointment no mirror ever owned (#1270 review round 21).
#[test]
fn a_local_appointment_under_two_shared_mirrors_gets_a_calendar_of_its_own() {
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-a".into(), name: "A".into(), kind: PublicFolderKind::Calendar });
    let mut bob = Account { id: 8, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    bob.opened_public.push(PublicFolder { id: "pf-b".into(), name: "B".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.accounts.push(bob);
    mb.calendars.push(Calendar {
        id: 46,
        name: "A".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-a".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 46,
        name: "B".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 8, id: "pf-b".into(), ..Default::default() },
        ..Default::default()
    });
    // (The mailbox's own appointment — it names no account — under the shared number.)
    let appt = mb.add_event(Event { calendar: 46, title: "Birthday".into(), ..Default::default() }).unwrap();
    mb.repair();
    let held = mb.event(appt).expect("the local appointment stands");
    assert_ne!(held.calendar, 46, "it no longer rides a mirror's number");
    let home = mb.calendars.iter().find(|c| c.id == held.calendar).expect("its calendar stands");
    assert_ne!(home.group, PUBLIC_GROUP, "it lives on an ordinary row no closing empties: {:?}", home.group);
    let a = mb.calendars.iter().find(|c| c.origin.account == 7 && c.origin.id == "pf-a").expect("Ada's mirror stands");
    let b = mb.calendars.iter().find(|c| c.origin.account == 8 && c.origin.id == "pf-b").expect("Bob's mirror stands");
    assert_ne!(a.id, b.id, "and the two mirrors are told apart: {} vs {}", a.id, b.id);
}

/// A local appointment a damaged file left on a public mirror's damaged number is no resident
/// of it: only events naming the mirror's own account follow the mirror over its renumbering,
/// even when its old number was unique. Left on a number no calendar carries, the orphan pass
/// gives the appointment one of the mailbox's own — the pick's closing no longer deletes an
/// appointment nobody's mirror owns (#1270 review round 22).
#[test]
fn a_local_appointment_does_not_follow_a_renumbered_public_mirror() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Public Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.calendars.push(Calendar {
        id: OUT_OF_RANGE,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let cached = mb
        .add_event(Event { calendar: OUT_OF_RANGE, origin: Origin { account: 7, id: "e-cached".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let local = mb.add_event(Event { calendar: OUT_OF_RANGE, title: "Birthday".into(), ..Default::default() }).unwrap();
    mb.repair();
    let mirror =
        mb.calendars.iter().find(|c| c.origin.account == 7 && c.origin.id == "pf-holidays").expect("the picked mirror is renumbered, not dropped").id;
    assert!(mirror != OUT_OF_RANGE, "the mirror left its damaged number: {mirror}");
    assert_eq!(mb.event(cached).expect("the cached appointment stands").calendar, mirror, "it follows the mirror its account names");
    let kept = mb.event(local).expect("the local appointment stands");
    assert_ne!(kept.calendar, mirror, "the appointment of the mailbox's own does not follow the mirror");
    assert!(
        mb.calendars.iter().find(|c| c.id == kept.calendar).is_some_and(|c| c.group != PUBLIC_GROUP),
        "it lives on an ordinary calendar the pick's closing leaves alone"
    );
}

/// What waits for another appointment, one that has the same server's name under the number the
/// recovered one named, is that one's and stays.
#[test]
fn a_change_of_another_appointment_with_the_recovered_ones_name_stays() {
    let mut mb = Mailbox::default();
    mb.calendars.push(Calendar { id: 40, name: "Calendar".into(), ..Default::default() });
    let origin = Origin { account: 47, id: "ev-same".into(), ..Default::default() };
    let recovered = mb.add_event(Event { calendar: 40, origin: origin.clone(), ..Default::default() }).unwrap();
    let hers = mb.add_event(Event { calendar: 40, origin, ..Default::default() }).unwrap();
    let edit = crate::remote::EventChange {
        account: 47,
        kind: crate::remote::EventChangeKind::Update,
        event: hers,
        remote: "ev-same".into(),
        ..Default::default()
    };
    mb.event_changes.push(edit.clone());
    let named = mb.keep_here(&[recovered], 40);
    mb.forget_named(named);
    assert!(mb.event(recovered).unwrap().origin.is_local());
    assert_eq!(mb.event_changes, [edit]);
}

/// An appointment made for an account whose mirror isn't under the shared number, and still waiting
/// to go up, is recovered as that account's: what waits to send it stays (CodeRabbit on #3184). When
/// nothing waits, it is kept on this computer (CodeRabbit on #3243).
#[test]
fn an_unsent_appointment_recovered_off_shared_mirrors_still_goes_up() {
    use crate::remote::{EventChange, EventChangeKind};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    for (id, email) in [(7, "ada@example.org"), (8, "bob@example.org")] {
        let mut a = Account { id, email: email.into(), kind: AccountKind::Exchange, ..Default::default() };
        a.opened_public.push(PublicFolder { id: "pf-x".into(), name: "X".into(), kind: PublicFolderKind::Calendar });
        mb.accounts.push(a);
        mb.calendars.push(Calendar {
            id: 46,
            name: "X".into(),
            group: PUBLIC_GROUP.into(),
            rights: Rights::Read,
            origin: Origin { account: id, id: "pf-x".into(), ..Default::default() },
            ..Default::default()
        });
    }
    // (The default calendar is Ada's, and the appointment is for Cy's account.)
    mb.accounts.push(Account { id: 9, email: "cy@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    for account in [7, 9] {
        let origin = Origin { account, ..Default::default() };
        mb.calendars.push(Calendar { id: 50 + account, name: "Calendar".into(), origin, ..Default::default() });
    }
    let appt = mb.add_event(Event { calendar: 46, origin: Origin { account: 9, ..Default::default() }, ..Default::default() }).unwrap();
    mb.event_changes.push(EventChange { account: 9, kind: EventChangeKind::Create, event: appt, token: "t-1".into(), ..Default::default() });
    // (One that nothing waits to send, and one Cy's server has.)
    let left = mb.add_event(Event { calendar: 46, origin: Origin { account: 9, ..Default::default() }, ..Default::default() }).unwrap();
    let served = Origin { account: 9, id: "ev-cy".into(), ..Default::default() };
    let served = mb.add_event(Event { calendar: 46, origin: served, ..Default::default() }).unwrap();
    mb.repair();
    let left = mb.event(left).expect("it stands too");
    assert!(left.origin.is_local(), "it is this computer's now: {:?}", left.origin);
    assert!(mb.calendars.iter().any(|c| c.id == left.calendar && c.origin.is_local()), "in a calendar no server keeps");
    assert_eq!(mb.event(served).map(|e| (e.origin.account, e.origin.id.as_str())), Some((9, "ev-cy")), "what a server has stays its own");
    let kept = mb.event(appt).expect("the appointment stands");
    assert_eq!(kept.origin.account, 9, "it is still Cy's");
    assert!(mb.calendars.iter().any(|c| c.id == kept.calendar && c.group != PUBLIC_GROUP), "off the mirrors");
    assert!(mb.event_changes.iter().any(|c| c.event == appt && c.account == 9), "and still waits to go up: {:?}", mb.event_changes);
}

/// Two picked mirrors of one account under one number are not told apart, and that guard only
/// decides which events may settle onto one of the rows: the appointment of the mailbox's own
/// must not wait on it — both picks close, and the number goes with the last one. The recovery
/// gives the appointment a calendar of its own even where the split stands aside (#1270 review
/// round 22).
#[test]
fn a_local_appointment_is_recovered_where_two_mirrors_of_one_account_share_a_number() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-a".into(), name: "A".into(), kind: PublicFolderKind::Calendar });
    ada.opened_public.push(PublicFolder { id: "pf-b".into(), name: "B".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    for (remote, name) in [("pf-a", "A"), ("pf-b", "B")] {
        mb.calendars.push(Calendar {
            id: 46,
            name: name.into(),
            group: PUBLIC_GROUP.into(),
            rights: Rights::Read,
            origin: Origin { account: 7, id: remote.into(), ..Default::default() },
            ..Default::default()
        });
    }
    let appt = mb.add_event(Event { calendar: 46, title: "Birthday".into(), ..Default::default() }).unwrap();
    mb.repair();
    let held = mb.event(appt).expect("the local appointment stands");
    assert_ne!(held.calendar, 46, "it no longer rides a number both picks take with them");
    let home = mb.calendars.iter().find(|c| c.id == held.calendar).expect("its calendar stands");
    assert_ne!(home.group, PUBLIC_GROUP, "it lives on an ordinary row no closing empties: {:?}", home.group);
}

/// A picked public book saved before an ordinary book of the same account, both under one
/// folder number: ownership cannot tell their contacts apart, and closing the pick deletes by
/// the Public row — kept, the mirror would take the ordinary book's contacts with its cache.
/// The ordinary book takes the number, and the pick stands, so the next refresh rebuilds the
/// mirror under a free number (#1270 review round 22).
#[test]
fn a_shared_folder_number_goes_to_the_ordinary_book_behind_the_mirror() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    // (The file holds the picked mirror first and Ada's ordinary book second under one number.)
    mb.contact_folders.push(ContactFolder { id: 60, account: 7, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: 60, account: 7, owner: FolderOwner::Own, ..Default::default() });
    let held = mb.add_contact(Contact { folder: 60, origin: Origin { account: 7, id: "c-own".into(), ..Default::default() }, ..Default::default() });
    mb.repair();
    let books: Vec<&ContactFolder> = mb.contact_folders.iter().filter(|f| f.id == 60).collect();
    assert_eq!(books.len(), 1, "one book keeps the number: {books:?}");
    assert_eq!(books[0].owner, FolderOwner::Own, "the ordinary book outlives the mirror saved ahead of it");
    let c = mb.contact(held).expect("the ordinary book's contact stands");
    assert_eq!(c.folder, 60, "it stays under the number its book kept");
    assert!(
        mb.contact_folders.iter().all(|f| f.remote != "pf-book" || f.owner != FolderOwner::Public),
        "the dropped mirror leaves no Public row for a closing to delete by"
    );
}

/// An ordinary calendar parked on the last number in range puts the allocator exactly on the
/// first out-of-range number — the picked mirror's damaged one. Unless the appointments that
/// cannot follow the mirror reserve the number, the allocator hands it back to the mirror and
/// the appointment of the mailbox's own rides the mirror again, and the pick's closing deletes
/// it with the cache (#1270 review round 23).
#[test]
fn a_renumbered_mirror_does_not_take_back_the_number_its_own_appointments_still_name() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Public Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.calendars.push(Calendar { id: AT_RANGE, name: "Work".into(), ..Default::default() });
    mb.calendars.push(Calendar {
        id: JUST_BEYOND,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let cached = mb
        .add_event(Event { calendar: JUST_BEYOND, origin: Origin { account: 7, id: "e-cached".into(), ..Default::default() }, ..Default::default() })
        .unwrap();
    let local = mb.add_event(Event { calendar: JUST_BEYOND, title: "Birthday".into(), ..Default::default() }).unwrap();
    mb.repair();
    let mirror = mb.calendars.iter().find(|c| c.origin.account == 7 && c.origin.id == "pf-holidays").expect("the picked mirror is repaired").id;
    assert_ne!(mirror, JUST_BEYOND, "the mirror does not take its damaged number back: {mirror}");
    assert_eq!(mb.event(cached).expect("the cached appointment stands").calendar, mirror, "it follows the mirror its account names");
    let kept = mb.event(local).expect("the local appointment stands");
    assert_ne!(kept.calendar, mirror, "the appointment of the mailbox's own does not ride the mirror");
    assert!(
        mb.calendars.iter().find(|c| c.id == kept.calendar).is_some_and(|c| c.group != PUBLIC_GROUP),
        "it lives on an ordinary calendar the pick's closing leaves alone"
    );
}

/// Two picked mirrors of different accounts share a number, and an appointment naming a third
/// account blocks the split without ever entering the recovery: it follows no mirror, yet both
/// mirrors stand, so orphan recovery passes it by — and closing the last pick would delete it
/// with them. Where no row under the number answers for the owner, the all-mirror recovery
/// gives it a calendar of its own (#1270 review round 23).
#[test]
fn an_appointment_naming_a_stranger_account_is_recovered_off_the_shared_mirrors() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    for (id, email) in [(7, "ada@example.org"), (8, "bob@example.org")] {
        let mut a = Account { id, email: email.into(), kind: AccountKind::Exchange, ..Default::default() };
        a.opened_public.push(PublicFolder { id: "pf-x".into(), name: "X".into(), kind: PublicFolderKind::Calendar });
        mb.accounts.push(a);
        mb.calendars.push(Calendar {
            id: 46,
            name: "X".into(),
            group: PUBLIC_GROUP.into(),
            rights: Rights::Read,
            origin: Origin { account: id, id: "pf-x".into(), ..Default::default() },
            ..Default::default()
        });
    }
    let appt =
        mb.add_event(Event { calendar: 46, origin: Origin { account: 9, id: "e-x".into(), ..Default::default() }, ..Default::default() }).unwrap();
    mb.repair();
    let held = mb.event(appt).expect("the appointment stands");
    assert_ne!(held.calendar, 46, "it no longer rides a number both picks take with them");
    let home = mb.calendars.iter().find(|c| c.id == held.calendar).expect("its calendar stands");
    assert_ne!(home.group, PUBLIC_GROUP, "it lives on an ordinary row no closing empties: {:?}", home.group);
}

/// A picked public mirror of one account stands under a number an ordinary book of another
/// account was saved under too: the ordinary row takes the number. The mirror has its pick to
/// rebuild it; the ordinary book has nothing — kept, it would also leave that account's own
/// contacts filed into a read-only mirror of somebody else's book (#1270 review round 23).
#[test]
fn an_ordinary_book_of_another_account_takes_the_number_behind_a_picked_mirror() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    let mut bob = Account { id: 8, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    bob.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    mb.accounts.push(bob);
    // (Bob's mirror was saved first, so it holds the number when Ada's own book comes along.)
    mb.contact_folders.push(ContactFolder { id: 46, account: 8, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: 46, account: 7, ..Default::default() });
    let cached = mb.add_contact(Contact { folder: 46, origin: Origin { account: 8, id: "c-m1".into(), ..Default::default() }, ..Default::default() });
    let own = mb.add_contact(Contact { folder: 46, origin: Origin { account: 7, id: "c-a1".into(), ..Default::default() }, ..Default::default() });
    mb.repair();
    let row = mb.contact_folders.iter().find(|f| f.id == 46).expect("one book stands under the number");
    assert_ne!(row.owner, FolderOwner::Public, "the mirror gives the number up: its pick rebuilds it under a free one");
    assert_eq!(row.account, 7, "the book standing under the number is Ada's own");
    assert_eq!(mb.contact(own).expect("Ada's contact stands").folder, 46, "and her contacts stay filed in her own book");
    assert!(mb.contact(cached).is_none(), "the mirror's cached row goes with its book, not into Ada's");
    let bob = mb.accounts.iter().find(|a| a.id == 8).expect("Bob's account stands");
    assert_eq!(bob.opened_public.len(), 1, "Bob's pick stands for the mirror to be read back");
}

/// The cross-account handover takes one of the incoming account's cap slots: an account already
/// at the cap keeps its mirror — the ordinary row it drops there had no room to stand in
/// anyway, and taking the number past the cap would let one book grow the cap through a
/// mirror (#1270 review round 23).
#[test]
fn an_ordinary_book_beyond_its_cap_does_not_take_the_number_behind_a_picked_mirror() {
    use crate::contact_sync::{ContactFolder, FolderOwner, MAX_CONTACT_FOLDERS};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    let mut bob = Account { id: 8, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    bob.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    mb.accounts.push(bob);
    mb.contact_folders.push(ContactFolder { id: 46, account: 8, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    for n in 0..MAX_CONTACT_FOLDERS {
        mb.contact_folders.push(ContactFolder { id: 100 + n as Id, account: 7, ..Default::default() });
    }
    // (Ada's book under the mirror's number is one past her account's cap.)
    mb.contact_folders.push(ContactFolder { id: 46, account: 7, ..Default::default() });
    mb.repair();
    let row = mb.contact_folders.iter().find(|f| f.id == 46).expect("one book stands under the number");
    assert_eq!(row.owner, FolderOwner::Public, "Ada's cap is full: the mirror keeps the number");
    assert_eq!(row.account, 8, "the mirror stands for its next refresh to be re-read under a free number");
    assert_eq!(mb.contact_folders.iter().filter(|f| f.account == 7).count(), MAX_CONTACT_FOLDERS, "Ada's books hold their cap");
}

/// A book beyond its account's cap under the number of another account's public book: a contact of
/// it is kept on this computer. One that names the number the renumbering would have given its
/// account names no account here, as no account gets a number the file names: it stays under the
/// number, and closing that book keeps it on this computer (CodeRabbit on #3243).
#[test]
fn a_contact_of_a_book_beyond_the_cap_leaves_another_accounts_public_book() {
    use crate::contact_sync::{ContactFolder, FolderOwner, MAX_CONTACT_FOLDERS};
    use crate::{PublicFolder, PublicFolderKind};
    let damaged = |named: Id| {
        let mut mb = Mailbox::default();
        let ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
        let mut bob = Account { id: 8, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
        bob.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
        mb.accounts.push(ada);
        mb.accounts.push(bob);
        mb.contact_folders.push(ContactFolder { id: 50, account: 8, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
        for n in 0..MAX_CONTACT_FOLDERS {
            let remote = format!("own-{n}");
            mb.contact_folders.push(ContactFolder { id: 100 + n as Id, account: OUT_OF_RANGE, remote, ..Default::default() });
        }
        mb.contact_folders.push(ContactFolder { id: 50, account: OUT_OF_RANGE, remote: "own-last".into(), ..Default::default() });
        let c =
            mb.add_contact(Contact { folder: 50, origin: Origin { account: named, id: "c-1".into(), ..Default::default() }, ..Default::default() });
        mb.repair();
        let number = mb.accounts.first().expect("Ada stands").id;
        (mb, number, c)
    };
    // (By the file's number, and by the one the repair would have given out: it gives none a file names.)
    let (_, number, _) = damaged(OUT_OF_RANGE);
    for named in [OUT_OF_RANGE, number] {
        let (mb, now, c) = damaged(named);
        let c = mb.contact(c).expect("the contact stands");
        if named == OUT_OF_RANGE {
            assert_eq!(now, number);
            assert!(c.folder == 0 && c.origin.is_local(), "naming {named}: on this computer: {} {:?}", c.folder, c.origin);
        } else {
            assert!(now > named, "no account gets a number the file names");
            assert_eq!((c.folder, c.origin.account), (50, named));
        }
    }
}

/// An ordinary book takes a mirror's number, and a second one of the mirror's own account is refused
/// under it: a contact of that account may be of the refused book, so it is kept on this computer,
/// not filed in the other account's book, whichever was saved first (CodeRabbit on #3243).
#[test]
fn a_replaced_mirror_counts_among_the_rows_that_shared_its_number() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mirror = ContactFolder { id: 46, account: 8, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() };
    let adas = ContactFolder { id: 46, account: 7, ..Default::default() };
    let bobs = ContactFolder { id: 46, account: 8, remote: "own-b".into(), ..Default::default() };
    for rows in [[&mirror, &adas, &bobs], [&adas, &mirror, &bobs]] {
        let mut mb = Mailbox::default();
        let ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
        let mut bob = Account { id: 8, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
        bob.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
        mb.accounts.push(ada);
        mb.accounts.push(bob);
        mb.contact_folders.extend(rows.into_iter().cloned());
        let either =
            mb.add_contact(Contact { folder: 46, origin: Origin { account: 8, id: "c-b1".into(), ..Default::default() }, ..Default::default() });
        mb.repair();
        assert_eq!(mb.contact_folders.iter().filter(|f| f.id == 46).map(|f| f.account).collect::<Vec<_>>(), [7]);
        let kept = mb.contact(either).expect("it may be of Bob's own book: kept");
        assert!(kept.folder == 0 && kept.origin.is_local(), "on this computer: {} {:?}", kept.folder, kept.origin);
    }
}

/// The same with both books of one account: a contact under the number may be of either, and closing
/// the public one would take it. It is kept on this computer (CodeRabbit on #3243).
#[test]
fn a_contact_of_a_book_beyond_the_cap_under_a_public_books_number_is_kept_here() {
    use crate::contact_sync::{ContactFolder, FolderOwner, MAX_CONTACT_FOLDERS};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    for (id, email) in [(7, "ada@example.org"), (8, "bob@example.org")] {
        let mut a = Account { id, email: email.into(), kind: AccountKind::Exchange, ..Default::default() };
        a.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
        mb.accounts.push(a);
    }
    for (id, account) in [(50, 7), (51, 8)] {
        mb.contact_folders.push(ContactFolder { id, account, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    }
    for n in 0..MAX_CONTACT_FOLDERS {
        mb.contact_folders.push(ContactFolder { id: 100 + n as Id, account: 7, remote: format!("own-{n}"), ..Default::default() });
    }
    for id in [50, 51] {
        mb.contact_folders.push(ContactFolder { id, account: 7, remote: "own-last".into(), ..Default::default() });
    }
    let mut add = |folder, account, id: &str| {
        mb.add_contact(Contact { folder, origin: Origin { account, id: id.into(), ..Default::default() }, ..Default::default() })
    };
    // (Under Bob's number, one that names nobody may be Ada's.)
    let (either, nobodys, bobs, anyones) = (add(50, 7, "c-1"), add(50, 0, "c-2"), add(51, 8, "c-3"), add(51, 0, "c-4"));
    mb.repair();
    assert!(mb.contact_folders.iter().any(|f| f.id == 50 && f.owner == FolderOwner::Public), "the public book keeps the number");
    for id in [either, nobodys, anyones] {
        let c = mb.contact(id).expect("the contact stands");
        assert!(c.folder == 0 && c.origin.is_local(), "on this computer: {} {:?}", c.folder, c.origin);
    }
    assert_eq!(mb.contact(bobs).map(|c| (c.folder, c.origin.account)), Some((51, 8)), "one that names Bob is of his book");
}

/// A server's contact in a public book that names no account is put under the book's, or it would pass
/// for one the owner has made; one made here is left as it is (CodeRabbit on #3243).
#[test]
fn a_public_books_contact_without_an_account_is_put_under_the_books() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    mb.contact_folders.push(ContactFolder { id: 50, account: 7, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    let served = mb.add_contact(Contact { folder: 50, origin: Origin { id: "c-1".into(), ..Default::default() }, ..Default::default() });
    let made = mb.add_contact(Contact { folder: 50, ..Default::default() });
    mb.repair();
    let served = mb.contact(served).expect("the book's contact stands");
    assert!(mb.public_books().contains(&(served.folder, served.origin.account)), "it is the public book's: {:?}", served.origin);
    assert_eq!(mb.contact(made).map(|c| c.origin.account), Some(0));
}

/// A queued edit the file saved under a number that stood for the account's own picked mirror
/// must not become sendable because an ordinary row of that account takes the number in the
/// repair: the note was queued for a book upload only ever reads, and its server id names a
/// public item — sent, it would edit somebody else's contact book (#1270 review round 23).
#[test]
fn a_queued_edit_for_a_swapped_out_mirror_never_becomes_sendable() {
    use crate::contact_sync::{ContactChange, ContactChangeKind, ContactField, ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    mb.contact_folders.push(ContactFolder { id: 50, account: 7, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: 50, account: 7, ..Default::default() });
    let base = Contact { folder: 50, origin: Origin { account: 7, id: "c-1".into(), ..Default::default() }, ..Default::default() };
    let contact = mb.add_contact(base.clone());
    mb.contact_changes.push(ContactChange {
        account: 7,
        kind: ContactChangeKind::Change,
        contact,
        folder: 50,
        remote: "c-1".into(),
        fields: [ContactField::DisplayName].into_iter().collect(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    let row = mb.contact_folders.iter().find(|f| f.id == 50).expect("the ordinary book stands under the number");
    assert_ne!(row.owner, FolderOwner::Public, "the ordinary book took the number");
    assert!(mb.contact_changes.is_empty(), "a note queued for the read-only mirror is no edit to send, swapped book or not");
    assert!(mb.contact(contact).is_some(), "the contact itself stands");
}

/// The same note saved while a stale mirror — its pick already gone — stood under the number:
/// the cache repair drops that row, and an ordinary book of the same account survives under
/// the number. The note was queued for the mirror upload only ever reads; kept, the ordinary
/// row would make it a sendable edit of a server item the owner may not write (#1270 review
/// round 23).
#[test]
fn a_queued_edit_under_a_stale_mirror_s_number_never_becomes_sendable() {
    use crate::contact_sync::{ContactChange, ContactChangeKind, ContactField, ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    // (Ada's pick of the public book is gone from the account: the mirror row is stale.)
    let ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    mb.accounts.push(ada);
    mb.contact_folders.push(ContactFolder { id: 50, account: 7, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: 50, account: 7, ..Default::default() });
    let base = Contact { folder: 50, origin: Origin { account: 7, id: "c-1".into(), ..Default::default() }, ..Default::default() };
    let contact = mb.add_contact(base.clone());
    mb.contact_changes.push(ContactChange {
        account: 7,
        kind: ContactChangeKind::Change,
        contact,
        folder: 50,
        remote: "c-1".into(),
        fields: [ContactField::DisplayName].into_iter().collect(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    mb.repair();
    let row = mb.contact_folders.iter().find(|f| f.id == 50).expect("the ordinary book stands under the number");
    assert_ne!(row.owner, FolderOwner::Public, "the stale mirror is gone and the ordinary book stands");
    assert!(mb.contact_changes.is_empty(), "a note queued for the stale mirror is no edit to send, surviving book or not");
    assert!(mb.contact(contact).is_some(), "the contact itself stands in the ordinary book");
}

/// A renumbered account's ordinary book shares its number with another account's picked
/// mirror: the renumber used to hand its queued notes over only when no second book shared
/// the number, and the note check then dropped the deletion for the number the note still
/// named. A note waits under (folder, account), and the account side tells whose book it
/// waited in even when the number is shared — the deletion rides the book it waited in, and
/// where the folder repair lets a mirror stand there instead, it goes as before
/// (#1270 review round 25).
#[test]
fn a_queued_deletion_in_a_shared_number_book_survives_the_renumber() {
    use crate::contact_sync::{ContactChange, ContactChangeKind, ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (Ada's mirror first: the folder repair swaps Bob's ordinary book into the number.)
    mb.contact_folders.push(ContactFolder { id: 60, account: 1, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    mb.contact_folders.push(ContactFolder {
        id: 60,
        account: OUT_OF_RANGE,
        remote: "books/bob".into(),
        owner: FolderOwner::Own,
        ..Default::default()
    });
    mb.contact_changes.push(ContactChange {
        account: OUT_OF_RANGE,
        kind: ContactChangeKind::Delete,
        contact: 999,
        folder: 60,
        remote: "b-9".into(),
        base: Some(Box::new(Contact {
            folder: 60,
            origin: Origin { account: OUT_OF_RANGE, id: "b-9".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    let row = mb.contact_folders.iter().find(|f| f.owner == FolderOwner::Own).expect("Bob's ordinary book stands");
    let fresh = row.account;
    assert_ne!(fresh, OUT_OF_RANGE, "and it stands under the number its renumbered account got");
    let note = mb.contact_changes.iter().find(|c| c.kind == ContactChangeKind::Delete).expect("the deletion waits on for the renumbered book");
    assert_eq!((note.account, note.folder), (fresh, 60), "the deletion names the account and the book it waited in");
}

/// A queued deletion whose damaged saved copy names the number of stale mirrors under ANOTHER
/// account's owner is somebody else's record: the purge takes the mirror's own answers — a copy
/// naming no owner included — and holds to the owner the late purge holds to. A copy naming the
/// queue's own account still goes with its mirror (#1270 review round 29).
#[test]
fn a_saved_copy_naming_a_stale_account_under_a_shared_damaged_number_stands() {
    use crate::remote::{EventChange, EventChangeKind, EventCheck};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: 3, email: "cat@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: 8, email: "zoe@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (Two stale mirrors sharing the damaged number: the purge below runs on every row under
    // it being a mirror's.)
    for (account, remote) in [(1u64, "pf-holidays"), (3u64, "pf-other")] {
        mb.calendars.push(Calendar {
            id: ALSO_OUT_OF_RANGE,
            name: "Public Holidays".into(),
            group: PUBLIC_GROUP.into(),
            origin: Origin { account, id: remote.into(), ..Default::default() },
            ..Default::default()
        });
    }
    // (Zoe's deletion, whose damaged copy names Ada's stale number under Ada's account.)
    let base = |account: Id, id: &str| Event {
        calendar: ALSO_OUT_OF_RANGE,
        origin: Origin { account, id: id.into(), ..Default::default() },
        ..Default::default()
    };
    mb.event_changes.push(EventChange {
        account: 8,
        kind: EventChangeKind::Delete,
        event: 900,
        remote: "ev-x".into(),
        base: Some(Box::new(base(1, "ev-x"))),
        ..Default::default()
    });
    mb.event_checks.push(EventCheck {
        account: 8,
        kind: EventChangeKind::Delete,
        event: 901,
        remote: "ev-y".into(),
        base: Some(Box::new(base(1, "ev-y"))),
        ..Default::default()
    });
    // (Ada's own response, naming the doomed number without an owner: the queue says whose it
    // is, and it goes with the mirror.)
    mb.event_changes.push(EventChange {
        account: 1,
        kind: EventChangeKind::Delete,
        event: 902,
        remote: "ev-z".into(),
        base: Some(Box::new(base(0, "ev-z"))),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.calendars.iter().all(|c| c.origin.id != "pf-holidays"), "the stale mirror went");
    assert!(mb.event_changes.iter().any(|c| c.event == 900), "Zoe's deletion stands: the damaged copy names Ada's account, not hers");
    assert!(mb.event_checks.iter().any(|c| c.event == 901), "and so does her check");
    assert!(mb.event_changes.iter().all(|c| c.event != 902), "Ada's own answer goes with her mirror");
}

/// The zero-number purge likewise: a queued write whose saved copy names 0 under an account the
/// repair is about to empty is somebody else's record while its owner stands — an identified
/// mirror's records still go with it, and so does a copy naming no owner (#1270 review round 29).
#[test]
fn a_saved_copy_naming_a_going_account_under_zero_stands_for_its_own() {
    use crate::remote::{EventChange, EventCheck};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: 8, email: "zoe@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 0,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-zero".into(), ..Default::default() },
        ..Default::default()
    });
    let event =
        mb.add_event(Event { calendar: 0, origin: Origin { account: 7, id: "ev-1".into(), ..Default::default() }, ..Default::default() }).unwrap();
    // (Zoe's deletion under 0, its damaged copy naming Ada's account.)
    mb.event_changes.push(EventChange {
        account: 8,
        event: 777,
        base: Some(Box::new(Event {
            id: 777,
            calendar: 0,
            origin: Origin { account: 7, id: "ev-x".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.event_checks.push(EventCheck {
        account: 8,
        kind: crate::remote::EventChangeKind::Delete,
        event: 778,
        base: Some(Box::new(Event {
            id: 778,
            calendar: 0,
            origin: Origin { account: 7, id: "ev-y".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    // (Ada's own, ownerless: the queue names her, and she is going.)
    mb.event_changes.push(EventChange {
        account: 7,
        event: 779,
        base: Some(Box::new(Event { id: 779, calendar: 0, ..Default::default() })),
        ..Default::default()
    });
    mb.repair();
    assert!(mb.event(event).is_none(), "Ada's cached zero-number appointment goes");
    assert!(mb.event_changes.iter().all(|c| c.event != 779), "and her own queued response with it");
    assert!(mb.event_changes.iter().any(|c| c.event == 777), "Zoe's deletion stands: the copy names Ada, and Ada is not Zoe");
    assert!(mb.event_checks.iter().any(|c| c.event == 778), "and so does her check");
}

/// A rekeyed mirror appointment can take the local id of the absent ordinary one a deletion
/// still waits for, and carry the very server name of it. For a deletion that is no longer
/// enough: the live event must also name the account the repair leaves the deletion under, or
/// the saved base decides — and the ordinary base sends the deletion along with its account's
/// new number instead of leaving it at the abandoned one (#1270 review round 29).
#[test]
fn a_rekeyed_mirror_event_does_not_hide_a_deletion_under_another_account() {
    use crate::remote::{EventChange, EventChangeKind};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    let mut bob = Account { id: 2, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    bob.opened_public.push(PublicFolder { id: "pf-x".into(), name: "Shared".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(bob);
    mb.calendars.push(Calendar {
        id: 46,
        name: "Work".into(),
        origin: Origin { account: OUT_OF_RANGE, id: "cal-1".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 47,
        name: "Public X".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 2, id: "pf-x".into(), ..Default::default() },
        ..Default::default()
    });
    // (The rekeyed: Ada's ordinary appointment is gone from here; the event standing under its
    // id is Bob's mirror row, saved under the same server name.)
    mb.events.insert(
        90,
        std::sync::Arc::new(Event {
            id: 90,
            calendar: 47,
            origin: Origin { account: 2, id: "e-1".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    mb.event_changes.push(EventChange {
        account: OUT_OF_RANGE,
        kind: EventChangeKind::Delete,
        event: 90,
        remote: "e-1".into(),
        base: Some(Box::new(Event {
            calendar: 46,
            origin: Origin { account: OUT_OF_RANGE, id: "e-1".into(), ..Default::default() },
            ..Default::default()
        })),
        ..Default::default()
    });
    mb.repair();
    let fresh = mb.accounts.iter().find(|a| a.email == "ada@example.org").expect("Ada stands").id;
    assert_ne!(fresh, OUT_OF_RANGE, "Ada's account was renumbered");
    let change = mb.event_changes.iter().find(|c| c.event == 90).expect("the deletion waits on");
    assert_eq!(
        change.account, fresh,
        "the deletion follows Ada's new number: Bob's rekeyed row under the absent one's id doesn't hide its ordinary base"
    );
    assert!(mb.event(90).is_some(), "and Bob's picked mirror keeps its appointment");
}

/// A move's Create dropped by repair takes its source's Delete with it, as the queue-cap
/// cleanup does: the deletion alone would empty the server of a contact nothing creates again.
/// A move whose Create stands waits on, untouched, and its link stands with it (#1270 review
/// round 29).
#[test]
fn a_dropped_move_create_takes_its_source_deletion() {
    use crate::contact_sync::{ContactChange, ContactChangeKind, ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    // (The picked public row saved first under 50; the ordinary destination book shares the
    // number and the account — repair swaps the ordinary row in and marks the number held.)
    mb.contact_folders.push(ContactFolder { id: 50, account: 7, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    mb.contact_folders.push(ContactFolder {
        id: 50,
        account: 7,
        remote: "books/oneself".into(),
        owner: FolderOwner::Own,
        writable: true,
        ..Default::default()
    });
    mb.contact_folders.push(ContactFolder {
        id: 40,
        account: 7,
        remote: "books/other".into(),
        owner: FolderOwner::Own,
        writable: true,
        ..Default::default()
    });
    // (The move into the shared number: the source is gone from here and its deletion waits;
    // the destination copy carries the link.)
    let dest = mb.add_contact(Contact {
        folder: 50,
        origin: Origin { account: 7, id: "c-d".into(), ..Default::default() },
        moved_from: 60,
        ..Default::default()
    });
    mb.contact_changes.push(ContactChange {
        account: 7,
        kind: ContactChangeKind::Delete,
        contact: 60,
        folder: 40,
        remote: "c-s".into(),
        base: Some(Box::new(Contact { folder: 40, origin: Origin { account: 7, id: "c-s".into(), ..Default::default() }, ..Default::default() })),
        ..Default::default()
    });
    mb.contact_changes.push(ContactChange { account: 7, kind: ContactChangeKind::Create, contact: dest, folder: 50, ..Default::default() });
    // (An ordinary move waiting whole: both changes stand, and the link stands with them.)
    let dest2 = mb.add_contact(Contact {
        folder: 40,
        origin: Origin { account: 7, id: "c-e".into(), ..Default::default() },
        moved_from: 61,
        ..Default::default()
    });
    mb.contact_changes.push(ContactChange {
        account: 7,
        kind: ContactChangeKind::Delete,
        contact: 61,
        folder: 40,
        remote: "c-t".into(),
        base: Some(Box::new(Contact { folder: 40, origin: Origin { account: 7, id: "c-t".into(), ..Default::default() }, ..Default::default() })),
        ..Default::default()
    });
    mb.contact_changes.push(ContactChange { account: 7, kind: ContactChangeKind::Create, contact: dest2, folder: 40, ..Default::default() });
    mb.repair();
    assert!(
        mb.contact_changes.iter().all(|c| !(c.kind == ContactChangeKind::Create && c.contact == dest)),
        "the destination Create over the held number couldn't be sent and went: {:?}",
        mb.contact_changes.iter().map(|c| (c.kind, c.contact)).collect::<Vec<_>>()
    );
    assert!(
        mb.contact_changes.iter().all(|c| !(c.kind == ContactChangeKind::Delete && c.contact == 60)),
        "its source deletion goes with it, never sent alone"
    );
    assert_eq!(mb.contact(dest).expect("the moved contact stands").moved_from, 0, "and the link that waited on the deletion is retired with it");
    assert_eq!(
        mb.contact_changes.iter().filter(|c| c.contact == 61 || c.contact == dest2).count(),
        2,
        "the ordinary move waits whole: both its changes stand"
    );
    assert_eq!(mb.contact(dest2).expect("its contact stands").moved_from, 61, "and its link stands with it");
}

/// A note the file saved under a public book's pair goes before the renumbering can move an
/// ordinary book under that pair and leave the note looking like the book's resident: nothing
/// here may make it sendable, and the report says what went (#1270 review round 28).
#[test]
fn a_note_saved_under_a_public_book_is_named_before_the_renumbering_moves() {
    use crate::contact_sync::{ContactChange, ContactChangeKind, ContactField, ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-book".into(), name: "Team".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    // (An account beyond range makes the repair renumber — the section that reads the saved
    // public pairs runs with it.)
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: 50, account: 1, remote: "pf-book".into(), owner: FolderOwner::Public, ..Default::default() });
    let base = Contact { folder: 50, origin: Origin { account: 1, id: "c-1".into(), ..Default::default() }, ..Default::default() };
    let contact = mb.add_contact(base.clone());
    mb.contact_changes.push(ContactChange {
        account: 1,
        kind: ContactChangeKind::Change,
        contact,
        folder: 50,
        remote: "c-1".into(),
        fields: [ContactField::DisplayName].into_iter().collect(),
        base: Some(Box::new(base)),
        ..Default::default()
    });
    let fixed = mb.repair();
    assert!(
        fixed.iter().any(|m| m.contains("against a public book dropped")),
        "the note is named while the pair still says it was saved for a public book: {fixed:?}"
    );
    assert!(mb.contact_changes.is_empty(), "a note against a book the account may only read sends nothing");
    assert!(mb.contact(contact).is_some(), "the mirror's contact itself stands");
}

/// An ordinary book that takes a shared number from a shown pick's mirror: its contacts follow
/// the book through the account's rename — the mirror's row is the one the folder repair hands
/// the number over from, so the number tells nobody's resident from a next one's there
/// (#1270 review round 28).
#[test]
fn a_contact_follows_its_book_taking_a_shown_mirror_s_number() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-books".into(), name: "Team book".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (Ada's shown mirror stands under 60 first; Bob's own book was saved under the same number.)
    mb.contact_folders.push(ContactFolder { id: 60, account: 1, remote: "pf-books".into(), owner: FolderOwner::Public, ..Default::default() });
    mb.contact_folders.push(ContactFolder {
        id: 60,
        account: OUT_OF_RANGE,
        remote: "books/bob".into(),
        owner: FolderOwner::Own,
        ..Default::default()
    });
    let bobs = mb.add_contact(Contact {
        folder: 60,
        origin: Origin { account: OUT_OF_RANGE, id: "c-bob".into(), ..Default::default() },
        ..Default::default()
    });
    let mirrored =
        mb.add_contact(Contact { folder: 60, origin: Origin { account: 1, id: "c-pf".into(), ..Default::default() }, ..Default::default() });
    mb.repair();
    let new_bob = mb.accounts.iter().find(|a| a.email == "bob@example.org").map(|a| a.id).expect("Bob's account stands");
    assert_ne!(new_bob, OUT_OF_RANGE, "Bob's account was renumbered");
    let b = mb.contact(bobs).expect("Bob's contact stands");
    assert_eq!((b.folder, b.origin.account), (60, new_bob), "his contact follows the book that keeps the number against the mirror");
    assert!(mb.contact(mirrored).is_none(), "the mirror's cached row goes with the mirror the swap-in drops");
    let book = mb.contact_folders.iter().find(|f| f.id == 60).expect("the book under 60 stands");
    assert_eq!((book.account, &book.owner), (new_bob, &FolderOwner::Own), "and it is Bob's own book now");
}

/// A move's source deletion waits for its destination Create (#1144): when the file saved the
/// destination in a public book nobody has shown — whose row, and the contact in it, the repair
/// removes — the link is read before that purge, or the deletion would go alone and delete the
/// source on the server with nothing to replace it (#1270 review round 30).
#[test]
fn a_source_deletion_goes_when_the_purge_took_its_destination_contact() {
    use crate::contact_sync::{ContactChange, ContactChangeKind, ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: 40, account: 1, remote: "books/ada".into(), owner: FolderOwner::Own, ..Default::default() });
    // (The destination book: a public row nobody has picked — a stale mirror the purge takes.)
    mb.contact_folders.push(ContactFolder { id: 50, account: 1, remote: "pf-old".into(), owner: FolderOwner::Public, ..Default::default() });
    let src_base = Contact { folder: 40, origin: Origin { account: 1, id: "c-src".into(), ..Default::default() }, ..Default::default() };
    let src = mb.add_contact(src_base.clone());
    let dest = mb.add_contact(Contact {
        folder: 50,
        origin: Origin { account: 1, id: "c-dest".into(), ..Default::default() },
        moved_from: src,
        ..Default::default()
    });
    // (The local copy of the source is gone already: only the server still needs telling.)
    assert!(mb.remove_contact(src).is_ok(), "the local copy leaves");
    mb.contact_changes.push(ContactChange {
        account: 1,
        kind: ContactChangeKind::Delete,
        contact: src,
        folder: 40,
        remote: "c-src".into(),
        base: Some(Box::new(src_base)),
        ..Default::default()
    });
    mb.contact_changes.push(ContactChange { account: 1, kind: ContactChangeKind::Create, contact: dest, folder: 50, ..Default::default() });
    mb.repair();
    assert!(
        mb.contact_changes.iter().all(|c| !(c.kind == ContactChangeKind::Delete && c.contact == src)),
        "the source deletion goes with the destination the purge took — never sent alone: {:?}",
        mb.contact_changes.iter().map(|c| (c.kind, c.contact)).collect::<Vec<_>>()
    );
}

/// The same wait when the account renumbering runs the purge: a damaged public row saved under
/// an ordinary book's pair makes the pair purge drop the destination Create — inside the
/// renumbering's section, before the round-30 capture point. The link is read before any
/// filter drops a Create, so the source deletion still goes with it and is never sent alone
/// (#1270 review round 32).
#[test]
fn a_source_deletion_goes_when_the_renumbering_purged_its_destination_create() {
    use crate::contact_sync::{ContactChange, ContactChangeKind, ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (An unrelated account beyond range makes the repair renumber — the section that purges
    // the saved public pairs runs with it.)
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: 40, account: 1, remote: "books/ada".into(), owner: FolderOwner::Own, ..Default::default() });
    // (Ada's ordinary destination book - and a damaged public row saved under its very pair:
    // the pair purge takes every change against the pair, this Create included.)
    mb.contact_folders.push(ContactFolder { id: 50, account: 1, remote: "books/ada-two".into(), owner: FolderOwner::Own, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: 50, account: 1, remote: "pf-old".into(), owner: FolderOwner::Public, ..Default::default() });
    let src_base = Contact { folder: 40, origin: Origin { account: 1, id: "c-src".into(), ..Default::default() }, ..Default::default() };
    let src = mb.add_contact(src_base.clone());
    let dest = mb.add_contact(Contact {
        folder: 50,
        origin: Origin { account: 1, id: "c-dest".into(), ..Default::default() },
        moved_from: src,
        ..Default::default()
    });
    // (The local copy of the source is gone already: only the server still needs telling.)
    assert!(mb.remove_contact(src).is_ok(), "the local copy leaves");
    mb.contact_changes.push(ContactChange {
        account: 1,
        kind: ContactChangeKind::Delete,
        contact: src,
        folder: 40,
        remote: "c-src".into(),
        base: Some(Box::new(src_base)),
        ..Default::default()
    });
    mb.contact_changes.push(ContactChange { account: 1, kind: ContactChangeKind::Create, contact: dest, folder: 50, ..Default::default() });
    let fixed = mb.repair();
    assert!(fixed.iter().any(|m| m.contains("against a public book dropped")), "the pair purge ran and took the Create with it: {fixed:?}");
    assert!(
        mb.contact_changes.iter().all(|c| !(c.kind == ContactChangeKind::Delete && c.contact == src)),
        "the source deletion goes with the Create the pair purge took — never sent alone: {:?}",
        mb.contact_changes.iter().map(|c| (c.kind, c.contact)).collect::<Vec<_>>()
    );
}

/// The same hand-over with both owners renumbered: the picks were clamped onto the renamed
/// accounts, so a mirror whose account is being renamed stands under the new number among the
/// shown books. Keying that lookup by the saved number would leave it uncounted and the
/// ordinary book beside it handing over nothing, while the folder repair still takes the
/// number — the contacts would stay behind (#1270 review round 32).
#[test]
fn a_contact_follows_its_book_when_both_owners_are_renumbered() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-books".into(), name: "Team book".into(), kind: PublicFolderKind::Contacts });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: ALSO_OUT_OF_RANGE, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    // (Ada's shown mirror stands under 60 first; Bob's own book was saved under the same
    // number. Both accounts are beyond range: each gets a number of its own.)
    mb.contact_folders.push(ContactFolder {
        id: 60,
        account: OUT_OF_RANGE,
        remote: "pf-books".into(),
        owner: FolderOwner::Public,
        ..Default::default()
    });
    mb.contact_folders.push(ContactFolder {
        id: 60,
        account: ALSO_OUT_OF_RANGE,
        remote: "books/bob".into(),
        owner: FolderOwner::Own,
        ..Default::default()
    });
    let bobs = mb.add_contact(Contact {
        folder: 60,
        origin: Origin { account: ALSO_OUT_OF_RANGE, id: "c-bob".into(), ..Default::default() },
        ..Default::default()
    });
    let mirrored = mb.add_contact(Contact {
        folder: 60,
        origin: Origin { account: OUT_OF_RANGE, id: "c-pf".into(), ..Default::default() },
        ..Default::default()
    });
    mb.repair();
    let new_ada = mb.accounts.iter().find(|a| a.email == "ada@example.org").map(|a| a.id).expect("Ada's account stands");
    let new_bob = mb.accounts.iter().find(|a| a.email == "bob@example.org").map(|a| a.id).expect("Bob's account stands");
    assert_ne!(new_ada, OUT_OF_RANGE, "Ada's account was renumbered");
    assert_ne!(new_bob, ALSO_OUT_OF_RANGE, "Bob's account was renumbered");
    let b = mb.contact(bobs).expect("Bob's contact stands");
    assert_eq!((b.folder, b.origin.account), (60, new_bob), "his contact follows the book that keeps the number against the mirror");
    assert!(mb.contact(mirrored).is_none(), "the mirror's cached row goes with the mirror the swap-in drops");
    let book = mb.contact_folders.iter().find(|f| f.id == 60 && f.account == new_bob).expect("Bob's book under 60 stands");
    assert_eq!(&book.owner, &FolderOwner::Own, "and it is Bob's own book now");
}

/// The same hand-over when the mirror sharing the number is stale: its pick is gone and the
/// folder repair removes its row, so the ordinary book alone keeps the number — and its contact
/// must follow the renumbered book just as much. Left at the abandoned number, the next refresh
/// indexes only the repaired one and adds the contact a second time (#1270 review round 33).
#[test]
fn a_contact_follows_its_book_when_the_shared_mirror_is_stale() {
    use crate::contact_sync::{ContactFolder, FolderOwner};
    let mut mb = Mailbox::default();
    // (Ada is in range and her pick is gone: the row under 60 is a stale mirror. Bob's account
    // is beyond range and gets a number of its own.)
    mb.accounts.push(Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: OUT_OF_RANGE, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.contact_folders.push(ContactFolder { id: 60, account: 1, remote: "pf-books".into(), owner: FolderOwner::Public, ..Default::default() });
    mb.contact_folders.push(ContactFolder {
        id: 60,
        account: OUT_OF_RANGE,
        remote: "books/bob".into(),
        owner: FolderOwner::Own,
        ..Default::default()
    });
    let bobs = mb.add_contact(Contact {
        folder: 60,
        origin: Origin { account: OUT_OF_RANGE, id: "c-bob".into(), ..Default::default() },
        ..Default::default()
    });
    let mirrored =
        mb.add_contact(Contact { folder: 60, origin: Origin { account: 1, id: "c-pf".into(), ..Default::default() }, ..Default::default() });
    let fixed = mb.repair();
    let new_bob = mb.accounts.iter().find(|a| a.email == "bob@example.org").map(|a| a.id).expect("Bob's account stands");
    assert_ne!(new_bob, OUT_OF_RANGE, "Bob's account was renumbered");
    let b = mb.contact(bobs).expect("Bob's contact stands");
    assert_eq!((b.folder, b.origin.account), (60, new_bob), "his contact follows the book whose stale mirror left the number: {fixed:?}");
    assert!(mb.contact(mirrored).is_none(), "the stale mirror's cached row goes with the mirror: {:?}", mb.contacts.keys().collect::<Vec<_>>());
}

/// A mirror the file saved under a padded label is brought back to the label itself before any
/// repair asks who is a mirror: the series asks carry this group to a server that knows one
/// spelling, and the stale-cache cleanup, the rights repair and the Close all read it too.
/// Another server's calendar that carries the label's name stays ordinary (#1270 review
/// round 32).
#[test]
fn a_padded_public_group_is_repaired_to_the_label() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-days".into(), name: "Team days".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: 2, email: "bob@example.org".into(), kind: AccountKind::Microsoft, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 30,
        name: "Team days".into(),
        group: " Public Folders ".into(),
        origin: Origin { account: 1, id: "pf-days".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar {
        id: 31,
        name: "Web group".into(),
        group: "Public Folders".into(),
        origin: Origin { account: 2, id: "cal-web".into(), ..Default::default() },
        ..Default::default()
    });
    let fixed = mb.repair();
    let mirror = mb.calendar(30).expect("the shown mirror stands");
    assert_eq!(mirror.group, crate::PUBLIC_GROUP, "the Exchange row comes back to the label: {fixed:?}");
    assert_eq!(mirror.rights, crate::Rights::Read, "and the label repair catches it for the rights pass too");
    let web = mb.calendar(31).expect("the web row stands");
    assert_eq!(web.group, "Public Folders", "another server's calendar with the label's name is nobody's mirror");
}

/// An appointment the mailbox made itself that a damaged file left on a mirror standing alone
/// under its number: the server never named it, so the pick's closing sweeps it away and nothing
/// brings it back. The repair gives it a calendar of the mailbox's own before that can happen
/// (#1270 review round 40).
#[test]
fn a_local_appointment_left_on_a_lonely_mirror_gets_a_calendar_of_its_own() {
    use crate::{Event, PUBLIC_GROUP, PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 1, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-cal".into(), name: "Team".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.calendars.push(Calendar {
        id: 46,
        name: "Team".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 1, id: "pf-cal".into(), ..Default::default() },
        ..Default::default()
    });
    let ev = mb.add_event(Event { calendar: 46, title: "Dentist".into(), ..Default::default() }).unwrap();
    mb.repair();
    let kept = mb.event(ev).cloned().expect("the mailbox's own appointment stands");
    assert_ne!(kept.calendar, 46, "it leaves the mirror");
    let home = mb.calendar(kept.calendar).expect("it stands on a calendar");
    assert_ne!(home.group, PUBLIC_GROUP, "on a calendar of the mailbox's own: {home:?}");
    assert!(home.origin.account == 0 && home.origin.id.is_empty(), "an ordinary row, not a server's: {:?}", home.origin);
}

/// A public address book on an account's list that no run has read yet stays on it as it was,
/// through a save, a load and the repair, and the account's own books and contacts too (#1263).
#[test]
fn a_kept_address_book_pick_survives_the_load_and_the_repair_untouched() {
    use crate::contact_sync::ContactFolder;
    let picks = vec![
        PublicFolder { id: "pf-phones".into(), name: "Phone list".into(), kind: PublicFolderKind::Contacts },
        PublicFolder { id: "pf-holidays".into(), name: "Team / Holidays".into(), kind: PublicFolderKind::Calendar },
    ];
    let mut mb = Mailbox::default();
    mb.accounts.push(Account {
        id: 3,
        email: "ada@example.org".into(),
        kind: AccountKind::Exchange,
        opened_public: picks.clone(),
        ..Default::default()
    });
    mb.contact_folders.push(ContactFolder { id: 40, account: 3, name: "Contacts".into(), writable: true, ..Default::default() });
    let kept = mb.add_contact(Contact { folder: 40, display_name: "Grace".into(), ..Default::default() });
    let saved = serde_json::to_string(&mb).unwrap();
    let mut loaded: Mailbox = serde_json::from_str(&saved).unwrap();
    loaded.repair();
    assert_eq!(loaded.account(3).unwrap().opened_public, picks, "the address book's pick stands beside the calendar's");
    assert!(loaded.contact_folders.iter().any(|f| f.id == 40 && f.account == 3), "the own book stays");
    assert!(loaded.contact(kept).is_some_and(|c| c.folder == 40), "and so does its contact");
}

/// A saved appointment of another account under a mirror that stands alone: it can't be the
/// mirror's, and closing the pick would take it away, so it goes to a calendar of the mailbox's
/// own; the mirror's own copy stays on the mirror (#3184 review).
#[test]
fn another_accounts_appointment_leaves_a_mirror_that_stands_alone() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.accounts.push(Account { id: 8, email: "ben@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let mut add = |account: Id, id: &str| {
        let origin = Origin { account, id: id.into(), ..Default::default() };
        mb.add_event(Event { calendar: 46, title: id.into(), origin, ..Default::default() }).unwrap()
    };
    let (theirs, others) = (add(7, "pf-ev"), add(8, "ben-ev"));
    mb.repair();
    assert_eq!(mb.event(theirs).unwrap().calendar, 46, "the mirror's own copy stays on it");
    let kept = mb.event(others).expect("the other account's appointment stands");
    assert_ne!(kept.calendar, 46, "and leaves the mirror");
    assert!(mb.calendar(kept.calendar).is_some_and(|c| c.group != PUBLIC_GROUP), "for a calendar no pick closes");
}

/// An appointment on a lone mirror that names the mirror's own account, but nothing of the server's,
/// and that nothing waits to send, was made here: it leaves for a calendar of the mailbox's own. One
/// with a server's name stays (CodeRabbit on #3243).
#[test]
fn an_appointment_no_server_named_leaves_its_accounts_own_mirror() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.calendars.push(Calendar {
        id: 46,
        name: "Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let mut add = |id: &str, series: &str| {
        let origin = Origin { account: 7, id: id.into(), series: series.into(), ..Default::default() };
        mb.add_event(Event { calendar: 46, title: "Fair".into(), origin, ..Default::default() }).unwrap()
    };
    let (made, copy, day) = (add("", ""), add("pf-ev", ""), add("", "pf-series"));
    mb.repair();
    let kept = mb.event(made).expect("the appointment stands");
    assert!(mb.calendar(kept.calendar).is_some_and(|c| c.id != 46 && c.origin.is_local()), "in calendar {}", kept.calendar);
    for theirs in [copy, day] {
        assert_eq!(mb.event(theirs).map(|e| e.calendar), Some(46), "the folder's own stays on it");
    }
}

/// An appointment that waited to go up, on a mirror whose pick is gone: the server never had it
/// and can't bring it back, so it stays, on this computer. The mirror's cached copies go, and
/// another account's appointment keeps its account (#3184 review).
#[test]
fn an_appointment_that_waited_to_go_up_outlives_a_mirror_no_longer_picked() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    for (id, email) in [(7, "ada@example.org"), (8, "ben@example.org")] {
        mb.accounts.push(Account { id, email: email.into(), kind: AccountKind::Exchange, ..Default::default() });
    }
    mb.calendars.push(Calendar {
        id: 46,
        name: "Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: 7, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    mb.calendars.push(Calendar { id: 1, name: "Calendar".into(), ..Default::default() });
    // (Another account's own calendar shares the number, and stays.)
    let origin = Origin { account: 8, id: "bens-work".into(), ..Default::default() };
    mb.calendars.push(Calendar { id: 46, name: "Work".into(), origin, ..Default::default() });
    let mut add = |account: Id, id: &str, title: &str| {
        let origin = Origin { account, id: id.into(), ..Default::default() };
        mb.add_event(Event { calendar: 46, title: title.into(), origin, ..Default::default() }).unwrap()
    };
    let (unsent, copy, others) = (add(7, "", "Dentist"), add(7, "pf-ev", "Fair"), add(8, "", "Bens"));
    mb.event_changes.push(EventChange { account: 7, kind: EventChangeKind::Create, event: unsent, token: "t".into(), ..Default::default() });
    mb.repair();
    let kept = mb.event(unsent).expect("the appointment the server never had stands");
    assert!(kept.origin.is_local(), "on this computer: {:?}", kept.origin);
    assert!(mb.calendar(kept.calendar).is_some_and(|c| c.origin.is_local()), "not in the other account's calendar: {}", kept.calendar);
    assert!(mb.event(copy).is_none(), "the mirror's copy goes with it");
    assert!(mb.event_changes.is_empty(), "nothing waits for the calendar that is gone: {:?}", mb.event_changes);
    assert_eq!(mb.event(others).expect("stands").origin.account, 8, "somebody else's keeps its account");
}

/// With no calendar here but one the server keeps, it gets a calendar of this computer's own:
/// nothing is queued to send it any more, so in the server's it would leave with that calendar
/// (#3184 review).
#[test]
fn an_appointment_that_waited_to_go_up_stays_out_of_the_servers_own_calendar() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    let own = Origin { account: 7, id: "calendar".into(), ..Default::default() };
    mb.calendars.push(Calendar { id: 40, name: "Calendar".into(), origin: own, ..Default::default() });
    let pick = Origin { account: 7, id: "pf-holidays".into(), ..Default::default() };
    mb.calendars.push(Calendar { id: 46, name: "Holidays".into(), group: PUBLIC_GROUP.into(), origin: pick, ..Default::default() });
    let origin = Origin { account: 7, ..Default::default() };
    let unsent = mb.add_event(Event { calendar: 46, title: "Dentist".into(), origin, ..Default::default() }).unwrap();
    mb.repair();
    let kept = mb.event(unsent).expect("the appointment the server never had stands");
    assert!(kept.origin.is_local(), "on this computer: {:?}", kept.origin);
    assert!(mb.calendar(kept.calendar).is_some_and(|c| c.origin.is_local()), "in a calendar no server keeps: {}", kept.calendar);
    assert!(mb.calendar(40).is_some_and(|c| !c.origin.is_local()), "the server's own calendar stands beside it");
}

/// The same for an appointment made on this computer that a damaged file left on a picked mirror:
/// moved off it, it doesn't go into a calendar the server keeps (#3184 review).
#[test]
fn an_appointment_made_here_leaves_a_mirror_for_no_calendar_of_the_servers() {
    let mut mb = Mailbox::default();
    let opened_public = vec![PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar }];
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, opened_public, ..Default::default() });
    let own = Origin { account: 7, id: "calendar".into(), ..Default::default() };
    mb.calendars.push(Calendar { id: 40, name: "Calendar".into(), origin: own, ..Default::default() });
    let pick = Origin { account: 7, id: "pf-holidays".into(), ..Default::default() };
    mb.calendars.push(Calendar { id: 46, name: "Holidays".into(), group: PUBLIC_GROUP.into(), origin: pick, ..Default::default() });
    let here = mb.add_event(Event { calendar: 46, title: "Dentist".into(), ..Default::default() }).unwrap();
    mb.repair();
    let kept = mb.event(here).expect("stands");
    assert!(mb.calendar(kept.calendar).is_some_and(|c| c.origin.is_local()), "in a calendar no server keeps: {}", kept.calendar);
    assert!(mb.calendar(46).is_some(), "the picked mirror stands");
}

/// Nor does one of another account that its server never named: in the first account's calendar it
/// would leave with that calendar. One queued to go up to the account whose calendar it goes to
/// still goes up (#3184 review).
#[test]
fn an_unsent_appointment_goes_only_to_a_servers_calendar_it_is_queued_for() {
    use crate::remote::{EventChange, EventChangeKind};
    let mut mb = Mailbox::default();
    let opened_public = vec![PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar }];
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, opened_public, ..Default::default() });
    mb.accounts.push(Account { id: 8, email: "ben@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    let own = Origin { account: 7, id: "calendar".into(), ..Default::default() };
    mb.calendars.push(Calendar { id: 40, name: "Calendar".into(), origin: own, ..Default::default() });
    let pick = Origin { account: 7, id: "pf-holidays".into(), ..Default::default() };
    mb.calendars.push(Calendar { id: 46, name: "Holidays".into(), group: PUBLIC_GROUP.into(), origin: pick, ..Default::default() });
    // (On the mirror with nothing queued, there with a create queued, and in no calendar at all.)
    // (905 has a create queued too, but of an account it isn't: that one can't send it.)
    for (event, calendar, account) in [(901, 46, 8), (902, 46, 8), (903, 999, 8), (904, 999, 7), (905, 46, 8)] {
        let origin = Origin { account, original: Some(1_700_000_000), ..Default::default() };
        mb.events.insert(event, std::sync::Arc::new(Event { id: event, calendar, origin, ..Default::default() }));
    }
    for (event, account) in [(902, 8), (904, 7), (905, 7)] {
        mb.event_changes.push(EventChange { account, kind: EventChangeKind::Create, event, token: format!("t{event}"), ..Default::default() });
    }
    mb.repair();
    for event in [901, 902, 903, 905] {
        let kept = mb.event(event).expect("stands");
        assert!(kept.origin.is_local(), "{event}: this computer's from now on: {:?}", kept.origin);
        assert_eq!(kept.origin.original, Some(1_700_000_000), "{event}: which day of an invitation it is stays known");
        assert!(mb.calendar(kept.calendar).is_some_and(|c| c.origin.is_local()), "{event}: in a calendar no server keeps: {}", kept.calendar);
    }
    let goes = mb.event(904).expect("stands");
    assert_eq!((goes.calendar, goes.origin.account), (40, 7), "the one queued for that account waits in its calendar");
    let queued: Vec<Id> = mb.event_changes.iter().map(|c| c.event).collect();
    assert_eq!(queued, [904], "and nothing waits for a calendar that is gone");
}

/// Nor into a calendar whose number a copy of a calendar on the web has too: that one's next
/// refresh would take it away (#3184 review).
#[test]
fn an_appointment_made_here_goes_to_no_number_a_subscribed_calendar_shares() {
    let mut mb = Mailbox::default();
    mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    let subscription = Some(Default::default());
    mb.calendars.push(Calendar { id: 40, name: "Matches".into(), subscription, ..Default::default() });
    mb.calendars.push(Calendar { id: 40, name: "Calendar".into(), ..Default::default() });
    mb.events.insert(901, std::sync::Arc::new(Event { id: 901, calendar: 999, ..Default::default() }));
    mb.repair();
    let home = mb.event(901).expect("stands").calendar;
    assert!(mb.calendars.iter().filter(|c| c.id == home).all(|c| !c.is_subscribed()), "in calendar {home}: {:?}", mb.calendars);
    assert!(mb.calendar(home).is_some(), "in a calendar");
}

/// The same where the file damaged the mirror's number, to 0 or to one out of range that two
/// mirrors share: those mirrors' copies go before the numbers are mended, and what waited to go up
/// stays all the same (#3184 review).
#[test]
fn an_appointment_that_waited_to_go_up_outlives_a_mirror_with_a_damaged_number() {
    use crate::remote::{EventChange, EventChangeKind};
    for number in [0, OUT_OF_RANGE] {
        let mut mb = Mailbox::default();
        mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
        // (The only other calendar is one the server keeps: no home for it either.)
        let own = Origin { account: 7, id: "calendar".into(), ..Default::default() };
        mb.calendars.push(Calendar { id: 40, name: "Calendar".into(), origin: own, ..Default::default() });
        for pick in ["pf-a", "pf-b"] {
            let origin = Origin { account: 7, id: pick.into(), ..Default::default() };
            mb.calendars.push(Calendar { id: number, name: pick.into(), group: PUBLIC_GROUP.into(), origin, ..Default::default() });
        }
        for (event, id) in [(901, ""), (902, "pf-ev")] {
            let origin = Origin { account: 7, id: id.into(), ..Default::default() };
            mb.events.insert(event, std::sync::Arc::new(Event { id: event, calendar: number, origin, ..Default::default() }));
        }
        mb.event_changes.push(EventChange { account: 7, kind: EventChangeKind::Create, event: 901, token: "t".into(), ..Default::default() });
        mb.repair();
        let kept = mb.event(901).expect("the appointment the server never had stands");
        assert!(kept.origin.is_local(), "{number}: on this computer: {:?}", kept.origin);
        assert!(mb.calendar(kept.calendar).is_some_and(|c| c.origin.is_local()), "{number}: in a calendar of the mailbox's own");
        assert!(mb.event(902).is_none(), "{number}: the mirror's copy goes with it");
        assert!(mb.event_changes.is_empty(), "{number}: {:?}", mb.event_changes);
    }
}

/// The repair gives an account the very number an appointment on its lone mirror was saved under:
/// nothing says whose the appointment is, and closing the pick would delete it. It goes to a
/// calendar of the mailbox's own and names no account; the mirror's own copy stays (CodeRabbit on
/// #3243).
#[test]
fn an_appointment_nobody_can_be_told_for_leaves_a_mirror_that_stands_alone() {
    use crate::{PublicFolder, PublicFolderKind};
    let mut mb = Mailbox::default();
    let mut ada = Account { id: OUT_OF_RANGE, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    ada.opened_public.push(PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(ada);
    mb.calendars.push(Calendar {
        id: 46,
        name: "Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: OUT_OF_RANGE, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let mut add = |account: Id, id: &str| {
        let origin = Origin { account, id: id.into(), ..Default::default() };
        mb.add_event(Event { calendar: 46, title: id.into(), origin, ..Default::default() }).unwrap()
    };
    // (47 is the number the mailbox hands out next, so Ada's account gets it.)
    let (theirs, unknown) = (add(OUT_OF_RANGE, "pf-ev"), add(47, "ev-none"));
    mb.repair();
    let account = mb.accounts[0].id;
    assert_ne!(account, 47, "a repair hands out no number the file names");
    assert_eq!((mb.event(theirs).unwrap().calendar, mb.event(theirs).unwrap().origin.account), (46, account), "the mirror's own copy stays on it");
    let kept = mb.event(unknown).expect("the appointment stands");
    assert_eq!(kept.origin.account, 47, "it keeps the number it names, which no account has: {:?}", kept.origin);
    assert!(mb.calendar(kept.calendar).is_some_and(|c| c.origin.is_local() && c.group != PUBLIC_GROUP), "in a calendar no pick closes");
}

/// The same swap with Ada's folder shown: a deletion of its copy, left at the number that is Bob's by
/// now, would go up to his server once the folder is closed. It goes with the repair; his own
/// deletion under that calendar number stays (CodeRabbit on #3184).
#[test]
fn a_shown_mirrors_deletion_is_not_left_to_the_account_that_took_its_number() {
    use crate::Id;
    use crate::remote::{EventChange, EventChangeKind};
    const TOP: Id = 1 << 53;
    let mut mb = Mailbox::default();
    mb.folders.push(Folder { id: TOP, ..Default::default() });
    let folder = PublicFolder { id: "pf-holidays".into(), name: "Public Holidays".into(), kind: PublicFolderKind::Calendar };
    let ada = Account { id: TOP + 2, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    mb.accounts.push(Account { opened_public: vec![folder], ..ada });
    mb.accounts.push(Account { id: TOP + 1, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.calendars.push(Calendar {
        id: 46,
        name: "Public Holidays".into(),
        group: PUBLIC_GROUP.into(),
        origin: Origin { account: TOP + 2, id: "pf-holidays".into(), ..Default::default() },
        ..Default::default()
    });
    let deletion = |account: Id, event: Id, remote: &str| EventChange {
        account,
        kind: EventChangeKind::Delete,
        event,
        remote: remote.into(),
        base: Some(Box::new(Event { calendar: 46, origin: Origin { account, id: remote.into(), ..Default::default() }, ..Default::default() })),
        ..Default::default()
    };
    mb.event_changes.push(deletion(TOP + 2, 800, "ev-ada"));
    mb.event_changes.push(deletion(TOP + 1, 801, "ev-bob"));
    mb.repair();
    let ids: Vec<Id> = mb.accounts.iter().map(|a| a.id).collect();
    assert!(ids.iter().all(|a| *a < TOP), "both accounts got numbers no account of the file had: {ids:?}");
    assert!(mb.calendars.iter().any(|c| c.origin.id == "pf-holidays"), "the folder is shown");
    let left: Vec<(Id, &str)> = mb.event_changes.iter().map(|c| (c.account, c.remote.as_str())).collect();
    // (Ada's is left under the number it was saved under, which no account has or will.)
    assert_eq!(left, [(TOP + 2, "ev-ada"), (ids[1], "ev-bob")]);
}

#[test]
fn a_repaired_owner_is_not_renamed_twice_by_a_swap() {
    const TOP: Id = 1 << 53;
    let mut mb = Mailbox::default();
    mb.folders.push(Folder { id: TOP, ..Default::default() });
    mb.accounts.push(Account { id: TOP + 2, email: "ada@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    mb.accounts.push(Account { id: TOP + 1, email: "bob@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
    let mut cy = Account { id: 7, email: "cy@example.org".into(), kind: AccountKind::Exchange, ..Default::default() };
    cy.opened_public.push(PublicFolder { id: "pf-mirror".into(), name: "Mirror".into(), kind: PublicFolderKind::Calendar });
    mb.accounts.push(cy);
    for (account, remote) in [(TOP + 2, "ada-work"), (TOP + 1, "bob-work")] {
        mb.calendars.push(Calendar {
            id: 40,
            name: remote.into(),
            origin: Origin { account, id: remote.into(), ..Default::default() },
            ..Default::default()
        });
    }
    mb.calendars.push(Calendar {
        id: 46,
        name: "Mirror".into(),
        group: PUBLIC_GROUP.into(),
        rights: Rights::Read,
        origin: Origin { account: 7, id: "pf-mirror".into(), ..Default::default() },
        ..Default::default()
    });
    mb.events.insert(
        900,
        std::sync::Arc::new(Event {
            id: 900,
            calendar: 46,
            title: "mirror copy".into(),
            origin: Origin { account: TOP + 1, id: "ev-bob".into(), ..Default::default() },
            ..Default::default()
        }),
    );
    mb.repair();
    let bob = mb.accounts.iter().find(|a| a.email == "bob@example.org").expect("Bob stands").id;
    let bob_calendar = mb.calendars.iter().find(|c| c.origin.id == "bob-work").expect("Bob's calendar stands").id;
    let recovered = mb.event(900).expect("the recovered event stands");
    assert_eq!(recovered.origin.account, bob, "the owner was resolved once");
    assert_eq!(recovered.calendar, bob_calendar, "the split must use Bob's resolved owner, not Ada's after a second rename");
}

/// An appointment that waits to go up, left on a picked mirror by a damaged file, keeps its queued
/// create where the repair gives its account another number too: it is asked about as of the account
/// the create names now (CodeRabbit on #3184).
#[test]
fn an_unsent_appointment_of_a_renumbered_account_still_goes_up() {
    use crate::remote::{EventChange, EventChangeKind};
    // (With and without a calendar row of the renumbered account's own, CodeRabbit on #3184.)
    for (number, row) in [(8, true), (OUT_OF_RANGE, true), (8, false), (OUT_OF_RANGE, false)] {
        let mut mb = Mailbox::default();
        let opened_public = vec![PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar }];
        mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, opened_public, ..Default::default() });
        mb.accounts.push(Account { id: number, email: "ben@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
        let own = Origin { account: number, id: "calendar".into(), ..Default::default() };
        if row {
            mb.calendars.push(Calendar { id: 40, name: "Calendar".into(), origin: own, ..Default::default() });
        }
        let pick = Origin { account: 7, id: "pf-holidays".into(), ..Default::default() };
        mb.calendars.push(Calendar { id: 46, name: "Holidays".into(), group: PUBLIC_GROUP.into(), origin: pick, ..Default::default() });
        // (On the mirror, and in no calendar at all.)
        for (event, calendar) in [(90, 46), (91, 999)] {
            let origin = Origin { account: number, ..Default::default() };
            mb.events.insert(event, std::sync::Arc::new(Event { id: event, calendar, origin, ..Default::default() }));
            let token = format!("t{event}");
            mb.event_changes.push(EventChange { account: number, kind: EventChangeKind::Create, event, token, ..Default::default() });
        }
        mb.repair();
        let ben = mb.accounts.iter().find(|a| a.email == "ben@example.org").unwrap().id;
        for event in [90, 91] {
            let kept = mb.event(event).expect("stands");
            assert_eq!(kept.origin.account, ben, "account {number}, row {row}, {event}: still its account's");
            if row {
                assert_eq!(kept.calendar, 40, "account {number}, {event}: in its account's calendar");
            }
            assert!(
                mb.event_changes.iter().any(|c| c.event == event && c.account == ben),
                "account {number}, row {row}, {event}: {:?}",
                mb.event_changes
            );
        }
    }
}

/// An appointment another account's server has, moved off a mirror, or out of no calendar at all,
/// goes to no calendar a third account's server keeps: it would leave with that one, and the change
/// that waits for it too. Its own account's default calendar takes it (CodeRabbit on #3184).
#[test]
fn another_accounts_appointment_goes_to_no_third_accounts_calendar() {
    use crate::remote::{EventChange, EventChangeKind};
    for keeps in [9, 8] {
        let mut mb = Mailbox::default();
        let opened_public = vec![PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar }];
        mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, opened_public, ..Default::default() });
        for (id, email) in [(8, "ben@example.org"), (9, "cleo@example.org")] {
            mb.accounts.push(Account { id, email: email.into(), kind: AccountKind::Exchange, ..Default::default() });
        }
        let first = Origin { account: keeps, id: "team".into(), ..Default::default() };
        mb.calendars.push(Calendar { id: 40, name: "Team".into(), origin: first, ..Default::default() });
        let pick = Origin { account: 7, id: "pf-holidays".into(), ..Default::default() };
        mb.calendars.push(Calendar { id: 46, name: "Holidays".into(), group: PUBLIC_GROUP.into(), origin: pick, ..Default::default() });
        for (event, calendar) in [(90, 46), (91, 999)] {
            let origin = Origin { account: 8, id: format!("ben-{event}"), ..Default::default() };
            let was = Event { id: event, calendar, title: "Review".into(), origin, ..Default::default() };
            let now = Event { title: "Review, moved".into(), ..was.clone() };
            mb.events.insert(event, std::sync::Arc::new(now));
            let (remote, token) = (was.origin.id.clone(), format!("t{event}"));
            let base = Some(Box::new(was));
            mb.event_changes.push(EventChange { account: 8, kind: EventChangeKind::Update, event, remote, token, base, ..Default::default() });
        }
        mb.repair();
        for event in [90, 91] {
            let kept = mb.event(event).expect("stands");
            assert_eq!((kept.origin.account, kept.title.as_str()), (8, "Review, moved"), "the default is {keeps}'s, {event}");
            let home = mb.calendar(kept.calendar).expect("a calendar");
            assert_eq!(home.origin.account, if keeps == 8 { 8 } else { 0 }, "the default is {keeps}'s, {event}: in {}", home.id);
            assert!(mb.event_changes.iter().any(|c| c.event == event), "the default is {keeps}'s, {event}: its change waits");
        }
    }
}

/// Nor does either go under a number that a copy of a calendar on the web has, whatever else a damaged
/// file left there: the next read of the copy would take it (CodeRabbit on #3184).
#[test]
fn an_unsent_appointment_goes_under_no_number_a_subscribed_calendar_has() {
    use crate::remote::{EventChange, EventChangeKind};
    for number in [8, OUT_OF_RANGE] {
        let mut mb = Mailbox::default();
        let opened_public = vec![PublicFolder { id: "pf-holidays".into(), name: "Holidays".into(), kind: PublicFolderKind::Calendar }];
        mb.accounts.push(Account { id: 7, email: "ada@example.org".into(), kind: AccountKind::Exchange, opened_public, ..Default::default() });
        mb.accounts.push(Account { id: number, email: "ben@example.org".into(), kind: AccountKind::Exchange, ..Default::default() });
        mb.calendars.push(Calendar { id: 40, name: "Matches".into(), subscription: Some(Default::default()), ..Default::default() });
        let own = Origin { account: number, id: "calendar".into(), ..Default::default() };
        mb.calendars.push(Calendar { id: 40, name: "Calendar".into(), origin: own, ..Default::default() });
        mb.calendars.push(Calendar { id: 40, name: "Mine".into(), ..Default::default() });
        let pick = Origin { account: 7, id: "pf-holidays".into(), ..Default::default() };
        mb.calendars.push(Calendar { id: 46, name: "Holidays".into(), group: PUBLIC_GROUP.into(), origin: pick, ..Default::default() });
        for (event, calendar) in [(90, 46), (91, 999)] {
            let origin = Origin { account: number, ..Default::default() };
            mb.events.insert(event, std::sync::Arc::new(Event { id: event, calendar, origin, ..Default::default() }));
            let token = format!("t{event}");
            mb.event_changes.push(EventChange { account: number, kind: EventChangeKind::Create, event, token, ..Default::default() });
        }
        mb.repair();
        for event in [90, 91] {
            let home = mb.event(event).expect("stands").calendar;
            let rows: Vec<&Calendar> = mb.calendars.iter().filter(|c| c.id == home).collect();
            assert!(!rows.is_empty() && rows.iter().all(|c| !c.is_subscribed()), "account {number}, {event}: in {home}");
        }
    }
}
