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
