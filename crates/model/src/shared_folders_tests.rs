// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whose a shared folder is and what it is for there (#1660), and the markers of the copies of
//! what is sent.

use crate::sync::{SENT_COPY_MARKER, is_sent_copy, is_shared_sent_copy, is_signed_sent_copy, own_sent_copy, sent_copy_marker, sent_copy_start};
use crate::{
    Account, AccountKind, Address, Folder, FolderKind, Id, Mailbox, Message, NO_SHARED_DELETED_ITEMS, SenderAddress, SenderKind, SharedPlace,
    WHOSE_FOLDER_UNKNOWN,
};

fn mailbox() -> (Mailbox, Id) {
    let mut mb = Mailbox::default();
    let account = mb.add_account(Account { email: "grace@example.org".into(), kind: AccountKind::Imap, ..Default::default() });
    (mb, account)
}

fn shared(mb: &mut Mailbox, account: Id, owner: &str, job: FolderKind) -> Id {
    let name = format!("{owner} {job:?} {}", mb.folders.len());
    let id = mb.add_folder(account, None, &name).unwrap();
    let f = mb.folder_mut(id).unwrap();
    (f.remote, f.theirs, f.shared_place) = (name, Some(true), Some(SharedPlace { owner: owner.into(), job }));
    id
}

#[test]
fn an_owners_folder_is_found_by_the_whole_address() {
    let (mut mb, account) = mailbox();
    shared(&mut mb, account, "xteam@example.org", FolderKind::Sent);
    shared(&mut mb, account, "team@example.org", FolderKind::Custom);
    let sent = shared(&mut mb, account, "Team@Example.org", FolderKind::Sent);
    assert_eq!(mb.shared_folder(account, " team@example.org ", FolderKind::Sent), Some(sent));
    for owner in ["", " ", "team", "team@example", "eam@example.org", "team@example.org.example"] {
        assert_eq!(mb.shared_folder(account, owner, FolderKind::Sent), None, "{owner}");
    }
    assert_eq!(mb.shared_folder(account, "team@example.org", FolderKind::Deleted), None);
    assert_eq!(mb.shared_folder(account, "team@example.org", FolderKind::Custom), None);
    assert_eq!(mb.shared_folder(account + 1, "team@example.org", FolderKind::Sent), None);
    // Not one the server no longer lists.
    mb.folder_mut(sent).unwrap().unlisted = true;
    assert_eq!(mb.shared_folder(account, "team@example.org", FolderKind::Sent), None);
}

#[test]
fn only_a_send_as_address_files_its_mail_there() {
    let (mut mb, account) = mailbox();
    let sent = shared(&mut mb, account, "team@example.org", FolderKind::Sent);
    let m = Message { account, from: Address::new("Team", "TEAM@example.org"), ..Default::default() };
    let files = |mb: &Mailbox| mb.files_sent_mail(mb.folder(sent).unwrap());
    assert_eq!((mb.shared_sent_items(&m), files(&mb)), (None, false));
    for (kind, there) in [(SenderKind::Alias, false), (SenderKind::SendAs, true)] {
        mb.account_mut(account).unwrap().sender_addresses = vec![SenderAddress { email: "team@example.org".into(), kind, ..Default::default() }];
        assert_eq!((mb.shared_sent_items(&m), files(&mb)), (there.then_some(sent), there), "{kind:?}");
    }
    let own = Message { account, from: Address::new("Grace", "grace@example.org"), ..Default::default() };
    assert_eq!(mb.shared_sent_items(&own), None);
}

/// The copy goes into the folder that was the Sent Items when the message went, whatever it is for
/// now, while that is there and the same owner's; one sent now goes into the one that is.
#[test]
fn a_shared_copy_stays_with_the_folder_its_marker_names() {
    let (mut mb, account) = mailbox();
    let was = shared(&mut mb, account, "team@example.org", FolderKind::Custom);
    let now = shared(&mut mb, account, "team@example.org", FolderKind::Sent);
    let m = Message { account, from: Address::new("Team", "TEAM@example.org"), ..Default::default() };
    for signed in [false, true] {
        let marker = sent_copy_marker(Some(was), signed, "place-0a1b");
        assert!(is_shared_sent_copy(&marker) && is_signed_sent_copy(&marker) == signed);
        assert_eq!(mb.sent_copy_folder(&m, &marker), Some(was));
        for marker in [
            sent_copy_marker(Some(now), signed, "0a1b"),
            sent_copy_marker(Some(999), signed, "0a1b"),
            format!("{}0a1b", sent_copy_start(true, signed)),
        ] {
            assert_eq!(mb.sent_copy_folder(&m, &marker), Some(now), "{marker}");
        }
        assert_eq!(sent_copy_marker(None, signed, "0a1b"), format!("{}0a1b", sent_copy_start(false, signed)));
        for change in [|f: &mut Folder| f.unlisted = true, |f: &mut Folder| f.shared_place = Some(SharedPlace::default())] {
            let before = mb.folder(was).cloned().unwrap();
            change(mb.folder_mut(was).unwrap());
            assert_eq!(mb.sent_copy_folder(&m, &marker), Some(now));
            *mb.folder_mut(was).unwrap() = before;
        }
    }
}

#[test]
fn a_shared_copys_marker_is_told_apart_and_becomes_one_of_the_owners_own() {
    for signed in [false, true] {
        let shared = format!("{}0a1b", sent_copy_start(true, signed));
        let own = format!("{}0a1b", sent_copy_start(false, signed));
        assert!(is_sent_copy(&shared) && is_shared_sent_copy(&shared) && is_signed_sent_copy(&shared) == signed);
        assert!(is_sent_copy(&own) && !is_shared_sent_copy(&own) && is_signed_sent_copy(&own) == signed);
        assert_eq!(own_sent_copy(&shared), own);
        assert_eq!(own_sent_copy(&own), own);
        // What an earlier version tells by: to it, this is no copy of what was sent.
        assert!(!shared.starts_with(SENT_COPY_MARKER));
    }
    assert_eq!(own_sent_copy(""), "");
    assert!(!is_sent_copy("mailcraft-place-1") && !is_sent_copy(""));
}

#[test]
fn a_file_keeps_whose_a_folder_is_and_reads_anything_in_its_place() {
    let kept = Folder { shared_place: Some(SharedPlace { owner: "team@example.org".into(), job: FolderKind::Sent }), ..Default::default() };
    let text = serde_json::to_string(&kept).unwrap();
    assert!(text.contains(r#""sharedPlace":{"owner":"team@example.org","job":"sent"}"#), "{text}");
    assert_eq!(serde_json::from_str::<Folder>(&text).unwrap(), kept);
    for odd in ["3", "null", r#"{"owner":7}"#, r#"{"job":"none such"}"#] {
        let read: Folder = serde_json::from_str(&format!(r#"{{"sharedPlace":{odd}}}"#)).unwrap();
        assert_eq!(read.shared_place, None, "{odd}");
    }
}

fn mail(mb: &mut Mailbox, account: Id, folder: Id) -> Id {
    mb.add_message(Message { account, folder, ..Default::default() }).unwrap()
}

#[test]
fn whats_deleted_in_a_shared_mailbox_goes_into_its_own_deleted_items() {
    let (mut mb, account) = mailbox();
    let own = mb.folder_of_kind(account, FolderKind::Deleted).unwrap();
    let inbox = shared(&mut mb, account, "team@example.org", FolderKind::Inbox);
    let bin = shared(&mut mb, account, "Team@example.org", FolderKind::Deleted);
    let under = shared(&mut mb, account, "team@example.org", FolderKind::Custom);
    mb.folder_mut(under).unwrap().parent = Some(bin);
    let ids = [mail(&mut mb, account, inbox), mail(&mut mb, account, under), mail(&mut mb, account, bin)];
    let good: Vec<bool> = ids.iter().map(|id| mb.goes_for_good(mb.message(*id).unwrap())).collect();
    assert_eq!(good, [false, true, true]);
    assert_eq!(mb.delete_messages(&ids).unwrap(), 2);
    assert_eq!(mb.message(ids[0]).unwrap().folder, bin);
    assert_eq!(mb.messages_in(own).count(), 0);
    // Moved by hand, or by a rule, into the owner's own Deleted Items: the same. One in the shared
    // ones stays there.
    let (one, gone) = (mail(&mut mb, account, inbox), mail(&mut mb, account, bin));
    mb.move_messages(&[one, gone], own).unwrap();
    assert_eq!([one, gone].map(|id| mb.message(id).unwrap().folder), [bin, bin]);
}

#[test]
fn without_deleted_items_there_nothing_is_deleted() {
    let (mut mb, account) = mailbox();
    let own = mb.folder_of_kind(account, FolderKind::Deleted).unwrap();
    let mine = mb.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let inbox = shared(&mut mb, account, "ivan@example.org", FolderKind::Inbox);
    shared(&mut mb, account, "team@example.org", FolderKind::Deleted);
    let ids = [mail(&mut mb, account, mine), mail(&mut mb, account, inbox)];
    let why = |e: crate::ModelError| e.to_string();
    assert!(mb.delete_messages(&ids).map_err(why).unwrap_err().contains(NO_SHARED_DELETED_ITEMS));
    assert!(mb.delete_message(ids[1]).map_err(why).unwrap_err().contains(NO_SHARED_DELETED_ITEMS));
    assert!(mb.move_messages(&ids, own).map_err(why).unwrap_err().contains(NO_SHARED_DELETED_ITEMS));
    assert_eq!(ids.map(|id| mb.message(id).unwrap().folder), [mine, inbox], "all of them or none");
    assert!(!mb.goes_for_good(mb.message(ids[1]).unwrap()));
    // A file from before doesn't say whose it is; a folder everyone shares is nobody's.
    let f = mb.folder_mut(inbox).unwrap();
    (f.shared_place, f.remote) = (None, "Shared Folders/ivan@example.org/INBOX".into());
    assert!(mb.delete_message(ids[1]).map_err(why).unwrap_err().contains(WHOSE_FOLDER_UNKNOWN));
    mb.folder_mut(inbox).unwrap().shared_place = Some(SharedPlace::default());
    mb.delete_message(ids[1]).unwrap();
    assert_eq!(mb.message(ids[1]).unwrap().folder, own);
}
