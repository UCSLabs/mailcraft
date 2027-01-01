// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The account whose Inbox MailCraft opens on (#1699): kept in the mailbox, apart from the default
//! account, and the default account's until one is chosen or once it is gone.

use crate::*;

/// A and B with an Inbox each, and B's shared mailbox; their ids.
fn accounts() -> (Mailbox, [Id; 3]) {
    let mut mb = Mailbox::with_local_account("Ada Lovelace", "a@example.org");
    let a = mb.accounts[0].id;
    let b = mb.add_account(Account { email: "b@example.org".into(), kind: AccountKind::Microsoft, ..Default::default() });
    let shared = mb.add_shared_mailbox(b, "team@example.org").unwrap();
    (mb, [a, b, shared])
}

fn start(mb: &Mailbox) -> Id {
    mb.folder(mb.inbox().unwrap()).unwrap().account
}

#[test]
fn the_inbox_chosen_is_the_one_opened_whichever_account_is_the_default() {
    let (mut mb, [a, b, shared]) = accounts();
    assert_eq!(start(&mb), a);
    assert!(!serde_json::to_string(&mb).unwrap().contains("startAccountId"));
    for id in [b, shared] {
        assert_eq!(mb.set_start_account(Some(id)), Ok(true));
        assert_eq!((start(&mb), mb.default_account().unwrap().id), (id, a));
        assert_eq!(mb.set_start_account(Some(id)), Ok(false));
    }
    mb.set_start_account(Some(a)).unwrap();
    mb.set_default_account(b).unwrap();
    assert_eq!(start(&mb), a);
    assert_eq!(mb.set_start_account(None), Ok(true));
    assert_eq!(start(&mb), b, "the default account's again");
}

#[test]
fn one_that_isnt_there_or_has_no_inbox_is_refused_or_passed_over() {
    let (mut mb, [a, b, _]) = accounts();
    assert!(mb.set_start_account(Some(999)).is_err());
    mb.set_start_account(Some(b)).unwrap();
    mb.folders.retain(|f| f.account != b);
    assert_eq!(start(&mb), a);
    assert!(mb.set_start_account(Some(b)).is_err());
    // An online archive, which the choice in the window doesn't list, isn't one either.
    let archive = mb.add_account(Account { kind: AccountKind::Microsoft, archive_of: Some(b), ..Default::default() });
    mb.start_account_id = archive;
    mb.folders.push(Folder { id: 900, account: archive, kind: FolderKind::Inbox, ..Default::default() });
    assert_eq!(start(&mb), a);
    assert!(mb.set_start_account(Some(archive)).is_err());
    mb.repair();
    assert_eq!(mb.start_account_id, 0);
}

/// Mail of a damaged file that has neither folder nor account goes to the owner's own Inbox, not
/// into the shared mailbox chosen to start on.
#[test]
fn mail_without_a_folder_goes_to_the_default_account() {
    let (mut mb, [a, _, shared]) = accounts();
    mb.set_start_account(Some(shared)).unwrap();
    let folder = mb.inbox().unwrap();
    let id = mb.add_message(Message { account: shared, folder, ..Default::default() }).unwrap();
    let mut lost = mb.message(id).unwrap().clone();
    (lost.account, lost.folder) = (999, 999);
    mb.messages.insert(id, lost.into());
    mb.repair();
    assert_eq!(mb.message(id).unwrap().account, a);
}

#[test]
fn the_choice_is_kept_and_goes_with_its_account() {
    let (mut mb, [a, b, shared]) = accounts();
    mb.set_start_account(Some(shared)).unwrap();
    let json = serde_json::to_string(&mb).unwrap();
    let mut back: Mailbox = serde_json::from_str(&json).unwrap();
    assert!(!back.repair().iter().any(|line| line.contains("start on")));
    assert_eq!(start(&back), shared);
    // The shared mailbox goes with the account it is opened through.
    mb.remove_account(b).unwrap();
    assert_eq!((start(&mb), mb.start_account_id), (a, 0));
    let next = back.clone().add_account(Account { email: "e@example.org".into(), ..Default::default() });
    for odd in [next.to_string().as_str(), "\"b\"", "-1", "null"] {
        let file = json.replace(&format!("\"startAccountId\":{shared}"), &format!("\"startAccountId\":{odd}"));
        assert_ne!(file, json);
        let mut read: Mailbox = serde_json::from_str(&file).unwrap();
        read.repair();
        assert_eq!((start(&read), read.start_account_id), (a, 0), "{odd}");
    }
}
