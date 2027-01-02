// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A session, its word index and its documents, on a mailbox whose file was replaced while it is open by a
//! link to a file of the owner's. (The storage by itself: `crates/store/src/store_place_tests.rs`.)

use super::*;

/// Whatever else writes beside a mailbox, or removes from there, does it beside the file that was
/// opened, or not at all.
#[test]
fn nothing_else_is_written_or_removed_where_such_a_link_leads() {
    for folder in [false, true] {
        let t = two(if folder { "place-rest-folder" } else { "place-rest" });
        let own = t.own.parent().unwrap().to_path_buf();
        // What a sweep would take, and documents, of the owner's mailbox.
        let stale = blob_file(&t.own, b"stale");
        fs::create_dir_all(stale.parent().unwrap()).unwrap();
        fs::write(&stale, b"stale").unwrap();
        let card = own.join("mailbox.mailcraft.dav").join("1").join("card");
        fs::create_dir_all(card.parent().unwrap()).unwrap();
        fs::write(&card, b"card").unwrap();
        fs::write(words_file(&t.own), b"words").unwrap();
        fs::write(own.join("mailbox.mailcraft.converting"), b"{}").unwrap();
        let place = crate::dav_raw::place(&t.path);
        // The word index, open since before.
        let mut index = crate::words::Index::new(Some(words_file(&t.path)));
        let word = |id: Id| crate::words::Doc::of(&Message { id, subject: format!("subject {id}"), ..Default::default() }, "words");
        index.insert(word(1), None);
        index.flush();
        assert!(words_file(&t.path).is_file());
        let before = everything(&own);
        let (at, to) = if folder { (t.path.parent().unwrap().to_path_buf(), own.clone()) } else { (t.path.clone(), t.own.clone()) };
        if !swap(&at, &to) {
            eprintln!("links can't be made here");
            return;
        }
        let same = |what: &str| assert!(everything(&own) == before, "{what}, folder: {folder}");
        assert!(sweep(&t.path, Duration::ZERO).is_err());
        same("sweep");
        let stale = ContentRef { sha256: Digest::of(b"stale").bytes(), len: 5 };
        assert_eq!(forget_when_saved(&t.path, 0, [stale]), 0);
        assert_eq!(forget_due(&t.path, u64::MAX), Swept::default());
        same("forget_due");
        let bytes = noise(77, 9_000);
        let _ = stash(&t.path, &Digest::of(&bytes), &bytes);
        same("stash");
        let _ = copy_content(&t.own, &t.path, &whole(&t.own));
        same("copy_content");
        assert_eq!(remove_unwritten(&t.path), 0);
        same("remove_unwritten");
        index.insert(word(2), None);
        index.flush();
        same("the word index");
        index.insert(word(3), None);
        index.compact();
        same("the word index written anew");
        let _ = crate::words::remove(&t.path);
        same("words removed");
        for mailbox in [&t.path, &place] {
            crate::dav_raw::drop_all(mailbox, 1);
            crate::dav_raw::retry_removals(mailbox);
            crate::dav_raw::settle();
            same("documents");
        }
        let key = seal::MailboxKey::random().unwrap();
        let id = seal::MailboxId::random().unwrap();
        let agreed = convert::Agreed::default();
        assert!(convert::encrypt(&t.path, id, &key, &agreed, &convert::ConvertProgress::default()).is_err());
        same("encrypt");
        assert!(convert::remove_left(&t.path).is_err());
        same("remove_left");
        assert!(convert::set_aside(&t.path).is_err());
        same("set_aside");
        convert::look_beside(&t.path);
        same("look_beside");
        for beside in parts_beside(&t.path) {
            assert!(fs::canonicalize(beside.parent().unwrap()).is_err() || !folder || !beside.starts_with(&own), "{}", beside.display());
        }
        drop(t.tmp);
    }
}

/// The window: the changes are kept, what is on disk is still read, and the mailbox can be saved
/// under another name.
#[test]
fn a_mailbox_whose_file_was_replaced_is_saved_somewhere_else() {
    let t = two("place-session");
    let before = everything(t.own.parent().unwrap());
    let mut s = Session::empty();
    s.run("file.open", &json!({"path": t.path.to_string_lossy()})).unwrap();
    let ids: Vec<Id> = s.mailbox.messages.keys().copied().collect();
    if !swap(&t.path, &t.own) {
        eprintln!("links to files can't be made here");
        return;
    }
    s.run("mail.markAllRead", &json!({})).unwrap();
    let why = s.run("file.save", &json!({})).unwrap_err().to_string();
    assert!(why.contains(ELSEWHERE), "{why}");
    assert!(s.dirty, "nothing was saved");
    let elsewhere = t.tmp.0.join("elsewhere.mailcraft");
    s.run("file.save", &json!({"path": elsewhere.to_string_lossy()})).unwrap();
    let saved = whole(&elsewhere);
    assert_eq!(saved.messages.len(), ids.len());
    assert!(ids.iter().all(|id| saved.message(*id).is_some_and(|m| m.read)));
    assert!(saved.messages.values().all(|m| m.attachments.iter().all(|a| !a.data.is_empty())));
    assert!(everything(t.own.parent().unwrap()) == before);
}

/// A name the owner gives to save to is taken as it is then, whatever was opened by it before.
#[test]
fn a_name_given_to_save_to_is_followed_as_it_is_then() {
    let t = two("place-named");
    if !swap(&t.path, &t.own) {
        eprintln!("links to files can't be made here");
        return;
    }
    let mut s = Session::new(t.open.clone());
    load_all(&t.path, &mut s.mailbox).unwrap();
    s.run("file.save", &json!({"path": t.path.to_string_lossy()})).unwrap();
    assert_eq!(whole(&t.own).messages.len(), t.open.messages.len());
}

/// The storage says it in English, having no other language; a session says the same in its owner's.
#[test]
fn the_storage_and_a_session_say_the_same_of_a_place_that_leads_elsewhere() {
    assert_eq!(crate::io::elsewhere_text().to_string(), mailcraft_store::io::ELSEWHERE);
}
