// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An account's own folders under a level its server lists as one that can't be opened (#2610):
//! Proton Mail Bridge keeps every folder the owner makes under `Folders`, and every label under
//! `Labels`, both `\\Noselect`. Each is shown in that level by its own name, as the server's tree
//! has it, not at the top of the account as `Folders › Work`.

use mailcraft_model::sync::ListedFolder;
use mailcraft_model::{AccountKind, Server};

use super::*;
use crate::fake::{Fake, FakeImap, FakeMailbox, ImapWorld};

const PASSWORD: &str = "hunter2";

fn mailbox(raw: &str, flags: &str) -> FakeMailbox {
    FakeMailbox { raw: raw.into(), flags: flags.into(), uid_validity: 7, messages: Vec::new(), refuse_open: false, next_uid: 0 }
}

/// What Proton Mail Bridge lists, with a Gmail-like closed level of standard folders beside it.
fn bridge() -> ImapWorld {
    let mailboxes = vec![
        mailbox("INBOX", "\\HasNoChildren"),
        mailbox("Sent", "\\HasNoChildren \\Sent"),
        mailbox("Folders", "\\Noselect \\HasChildren"),
        mailbox("Folders/Clients", "\\HasChildren"),
        mailbox("Folders/Clients/Acme", "\\HasNoChildren"),
        mailbox("Folders/Finance", "\\HasNoChildren"),
        mailbox("Labels", "\\Noselect \\HasChildren"),
        mailbox("Labels/Urgent", "\\HasNoChildren"),
        mailbox("[Mail]", "\\Noselect \\HasChildren"),
        mailbox("[Mail]/Bin", "\\HasNoChildren \\Trash"),
        mailbox("Old/2019", "\\HasNoChildren"),
    ];
    ImapWorld { user: "ada".into(), password: PASSWORD.into(), mailboxes, delimiter: Some('/'), ..Default::default() }
}

fn request(imap: &FakeImap) -> SyncRequest {
    let account = Account {
        id: 7,
        email: "ada@example.org".into(),
        kind: AccountKind::Imap,
        incoming: Some(Server { host: "127.0.0.1".into(), port: imap.port, security: Security::None }),
        username: "ada".into(),
        ..Default::default()
    };
    SyncRequest { account, password: PASSWORD.into(), ..Default::default() }
}

fn at<'a>(listed: &'a [ListedFolder], remote: &str) -> Option<(&'a str, &'a str, bool)> {
    listed.iter().find(|f| f.remote == remote).map(|f| (f.parent.as_str(), f.name.as_str(), f.holds_only))
}

#[test]
fn a_folder_under_a_level_that_cant_be_opened_lies_in_it_under_its_own_name() {
    let imap = Fake::imap(bridge());
    let result = sync(&request(&imap));
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let listed = &result.listed;
    // The closed levels come as folders that only hold others, each once, before what they hold.
    assert_eq!(at(listed, "Folders"), Some(("", "Folders", true)));
    assert_eq!(at(listed, "Labels"), Some(("", "Labels", true)));
    assert_eq!(listed.iter().filter(|f| f.remote == "Folders").count(), 1);
    let place = |remote: &str| listed.iter().position(|f| f.remote == remote);
    assert!(place("Folders") < place("Folders/Clients"));
    // What they hold is named by its last part, and takes mail as before.
    assert_eq!(at(listed, "Folders/Clients"), Some(("Folders", "Clients", false)));
    assert_eq!(at(listed, "Folders/Finance"), Some(("Folders", "Finance", false)));
    assert_eq!(at(listed, "Labels/Urgent"), Some(("Labels", "Urgent", false)));
    // A folder inside one that is read is in it, as ever.
    assert_eq!(at(listed, "Folders/Clients/Acme"), Some(("Folders/Clients", "Acme", false)));
}

#[test]
fn nothing_is_made_above_a_standard_folder_or_under_a_level_the_server_doesnt_list() {
    let imap = Fake::imap(bridge());
    let result = sync(&request(&imap));
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let listed = &result.listed;
    // The Deleted Items of the account is no folder of a `[Mail]` shown beside it.
    assert_eq!(at(listed, "[Mail]"), None);
    assert_eq!(listed.iter().find(|f| f.remote == "[Mail]/Bin").map(|f| f.kind), Some(FolderKind::Deleted));
    // `Old` isn't listed at all: its folder keeps naming it, and nothing is made for it.
    assert_eq!(at(listed, "Old"), None);
    assert_eq!(at(listed, "Old/2019"), Some(("Old", "2019", false)));
}

/// Only the levels the server lists are made (found in review on a Dovecot server): `A` above a
/// listed `A/B` is not, and `A/B` names it by its path, as a folder whose parent isn't listed does.
#[test]
fn a_level_above_a_closed_one_is_made_only_when_it_is_listed() {
    let mut world = bridge();
    world.mailboxes.extend([
        mailbox("A/B", "\\Noselect \\HasChildren"),
        mailbox("A/B/C", "\\HasNoChildren"),
        mailbox("X", "\\Noselect \\HasChildren"),
        mailbox("X/Y", "\\Noselect \\HasChildren"),
        mailbox("X/Y/Z", "\\HasNoChildren"),
    ]);
    let imap = Fake::imap(world);
    let result = sync(&request(&imap));
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    let listed = &result.listed;
    assert_eq!(at(listed, "A"), None);
    assert_eq!(at(listed, "A/B"), Some(("A", "B", true)));
    assert_eq!(at(listed, "A/B/C"), Some(("A/B", "C", false)));
    // Every level listed: the whole chain is there.
    assert_eq!(at(listed, "X"), Some(("", "X", true)));
    assert_eq!(at(listed, "X/Y"), Some(("X", "Y", true)));
    assert_eq!(at(listed, "X/Y/Z"), Some(("X/Y", "Z", false)));
}

/// A level that isn't listed takes no place from one that is: with room for one more folder, the
/// listed `A/B` has it.
#[test]
fn the_last_place_in_a_listing_goes_to_the_level_the_server_lists() {
    let own = |name: String, flags: &[&str]| Mailbox {
        raw: name.clone(),
        name,
        delimiter: Some('/'),
        flags: flags.iter().map(|f| f.to_string()).collect(),
    };
    let mut mailboxes = vec![own("A/B".into(), &["\\Noselect"]), own("A/B/C".into(), &[])];
    mailboxes.extend((0..MAX_FOLDERS - 2).map(|n| own(format!("F{n}"), &[])));
    let others = Others::default();
    let plan = planned(&mailboxes, &[], false, &others);
    assert_eq!(plan.len(), MAX_FOLDERS - 1);
    let listed = listed_among(&plan, &others, false, &mailboxes);
    assert_eq!(listed.len(), MAX_FOLDERS);
    assert_eq!(at(&listed, "A/B"), Some(("A", "B", true)));
    assert_eq!(at(&listed, "A/B/C"), Some(("A/B", "C", false)));
}

/// Gmail's labels have a rule of their own: its closed `[Gmail]` is never shown, even above a
/// folder that isn't a standard one.
#[test]
fn gmails_closed_level_is_left_out() {
    let own = |name: &str, flags: &[&str]| Mailbox {
        raw: name.into(),
        name: name.into(),
        delimiter: Some('/'),
        flags: flags.iter().map(|f| f.to_string()).collect(),
    };
    let mailboxes = [own("INBOX", &[]), own("[Gmail]", &["\\Noselect"]), own("[Gmail]/Important", &["\\Important"])];
    let others = Others::default();
    let plan = planned(&mailboxes, &[], false, &others);
    let listed = listed_among(&plan, &others, true, &mailboxes);
    assert_eq!(at(&listed, "[Gmail]"), None);
}

/// A closed level of the account's own is the account's own, as what it holds is: when the server
/// stops listing both, the level can be settled with its folders. Without namespaces to say whose
/// a folder is, nothing is taken for the account's own.
#[test]
fn a_closed_level_is_the_accounts_own_when_the_namespaces_say_so() {
    let theirs = |listed: &[ListedFolder], remote: &str| listed.iter().find(|f| f.remote == remote).map(|f| f.theirs);
    let mut world = bridge();
    world.namespace = Some((String::new(), "/".into()));
    let imap = Fake::imap(world);
    let result = sync(&request(&imap));
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    for remote in ["Folders", "Labels", "Folders/Clients", "Folders/Finance", "Labels/Urgent"] {
        assert_eq!(theirs(&result.listed, remote), Some(false), "{remote}");
    }

    let mut world = bridge();
    world.namespace = None;
    let imap = Fake::imap(world);
    let result = sync(&request(&imap));
    assert!(result.errors.is_empty(), "{:?}", result.errors);
    for remote in ["Folders", "Labels", "Folders/Finance"] {
        assert_eq!(theirs(&result.listed, remote), Some(true), "{remote}");
    }
}
