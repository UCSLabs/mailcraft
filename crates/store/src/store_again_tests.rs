// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Content that is gone from the content folder, or damaged there, is written again from what a
//! message has in memory (#3100).

use mailcraft_model::AccountKind;

use super::*;

/// `text`'s text found missing, as by a message opened that has it on disk alone.
fn found_missing(path: &Path, bytes: &[u8]) {
    assert!(Content.gone_with_folder(path, &Ref::of(bytes).to_model()));
}

/// What is still thought missing of the mailbox at `path`.
fn still_lost(path: &Path) -> HashSet<Digest> {
    lock(&shared(path).state).lost.clone()
}

/// A folder found gone took the content of every message along: the bodies in memory of messages
/// nobody changed are written again too, by a save of another change and in a mailbox with none.
#[test]
fn what_unchanged_messages_have_in_memory_is_written_again() {
    for changed in [true, false] {
        let mb = on_server(24, AccountKind::Exchange);
        let (text, file) = text_and_file(&mb);
        let tmp = Temp::new("lost-unchanged");
        let path = tmp.file();
        save(&path, &mb).unwrap();
        clear_cache();
        let mut now = opened_as(&path, Launch::default()).mailbox;
        let body = now.message(text).unwrap().body.text.clone();
        assert!(body.len() > INLINE_MAX, "in memory");
        lose(&path, &mb, text, file);
        // (The attachment is on disk alone: nobody has it any more.)
        let attachment = mb.message(file).unwrap().attachments[0].data.clone();
        found_missing(&path, &attachment);
        let other = *newest_first(&mb).iter().find(|id| **id != text && **id != file).unwrap();
        let before = fs::read(&path).unwrap();
        let saved = if changed { save_changed(&path, &mut now, other) } else { save(&path, &now).unwrap() };
        assert_eq!(saved.blobs, 1, "changed: {changed}");
        assert_eq!(fs::read(blob_file(&path, body.as_bytes())).unwrap(), body.as_bytes(), "changed: {changed}");
        assert_eq!(fs::read(&path).unwrap() == before, !changed, "a mailbox nobody changed isn't rewritten");
        // What nobody has is still missing, and asks for nothing at every save from here.
        assert_eq!(still_lost(&path), HashSet::from([Digest::of(&attachment)]), "changed: {changed}");
        assert!(Content.fetch(&path, &Ref::of(&attachment).to_model()).is_err());
        let again = save(&path, &now).unwrap();
        assert!(again.unchanged && again.blobs == 0, "changed: {changed}");
    }
}

/// Whether a message's content is in memory may change with nothing to say in the mailbox file:
/// what is written again goes by how the message is now.
#[test]
fn what_is_written_again_goes_by_what_is_in_memory_now() {
    let mb = on_server(24, AccountKind::Exchange);
    let (text, file) = text_and_file(&mb);
    let tmp = Temp::new("lost-relinked");
    let path = tmp.file();
    save(&path, &mb).unwrap();
    clear_cache();
    let mut now = opened_as(&path, Launch::default()).mailbox;
    // The text let go of, the attachment read; both saved as the file has them.
    let lean = evictable(&KeptNow::of(&path).unwrap(), text, now.message(text).unwrap()).unwrap();
    now.messages.insert(text, Arc::new(lean));
    let was = mb.message(file).unwrap().attachments[0].data.clone();
    let mut read = now.message(file).unwrap().clone();
    (read.attachments[0].data, read.attachments[0].kept) = (was.clone(), None);
    now.messages.insert(file, Arc::new(read));
    assert!(save(&path, &now).unwrap().unchanged);
    lose(&path, &mb, text, file);
    let body = mb.message(text).unwrap().body.text.clone();
    found_missing(&path, body.as_bytes());
    let other = *newest_first(&mb).iter().find(|id| **id != text && **id != file).unwrap();
    save_changed(&path, &mut now, other);
    assert!(!blob_file(&path, body.as_bytes()).exists(), "nothing is written for what isn't in memory");
    assert!(fs::read(blob_file(&path, &was)).unwrap() == *was);
}

/// Content written again, or found whole after all, is no longer thought missing, whether the
/// mailbox file was appended to or written whole; what isn't there still is.
#[test]
fn content_written_again_is_no_longer_thought_missing() {
    for whole in [false, true] {
        for back in [false, true] {
            let why = format!("whole: {whole}, back by itself: {back}");
            let mb = on_server(24, AccountKind::Exchange);
            let (text, file) = text_and_file(&mb);
            let tmp = Temp::new("lost-settled");
            let path = tmp.file();
            save(&path, &mb).unwrap();
            clear_cache();
            let mut now = opened_as(&path, Launch::default()).mailbox;
            lose(&path, &mb, text, file);
            let (body, attachment) = (mb.message(text).unwrap().body.text.clone(), mb.message(file).unwrap().attachments[0].data.clone());
            found_missing(&path, body.as_bytes());
            found_missing(&path, &attachment);
            if back {
                fs::write(blob_file(&path, body.as_bytes()), &body).unwrap();
            }
            if whole {
                lock(&shared(&path).state).disk = None;
            }
            let saved = save_changed(&path, &mut now, text);
            assert_eq!((saved.compacted, saved.blobs), (whole, usize::from(!back)), "{why}");
            assert_eq!(still_lost(&path), HashSet::from([Digest::of(&attachment)]), "{why}");
        }
    }
}

/// Parts of a message that come one save after another are each written, though all that was
/// found missing is there again by then.
#[test]
fn a_part_that_comes_in_a_later_save_is_written_too() {
    let mb = on_server(24, AccountKind::Exchange);
    let (text, file) = text_and_file(&mb);
    let tmp = Temp::new("lost-one-by-one");
    let path = tmp.file();
    save(&path, &mb).unwrap();
    clear_cache();
    let mut now = opened_as(&path, Launch::default()).mailbox;
    lose(&path, &mb, text, file);
    let was = mb.message(file).unwrap().attachments[0].data.clone();
    found_missing(&path, mb.message(text).unwrap().body.text.as_bytes());
    save_changed(&path, &mut now, text);
    assert!(still_lost(&path).is_empty());
    let m = now.message_mut(file).unwrap();
    (m.attachments[0].data, m.attachments[0].kept) = (was.clone(), None);
    save(&path, &now).unwrap();
    assert!(fs::read(blob_file(&path, &was)).unwrap() == *was);
}

/// Content that can't be written again, its folder out of reach, never stops the mailbox from
/// being saved; it is written once it can be. New content that can't be written still does.
#[test]
fn a_folder_that_cannot_be_written_to_stops_no_save_that_adds_nothing() {
    let mb = on_server(24, AccountKind::Exchange);
    let (text, file) = text_and_file(&mb);
    let tmp = Temp::new("lost-out-of-reach");
    let path = tmp.file();
    save(&path, &mb).unwrap();
    clear_cache();
    let mut now = opened_as(&path, Launch::default()).mailbox;
    let body = now.message(text).unwrap().body.text.clone();
    let dir = blob_dir(&path);
    let away = path.with_file_name("away");
    fs::rename(&dir, &away).unwrap();
    // Something that is no folder in its place.
    fs::write(&dir, b"x").unwrap();
    let attachment = mb.message(file).unwrap().attachments[0].data.clone();
    assert!(Content.fetch(&path, &Ref::of(&attachment).to_model()).is_err());
    assert!(!save_changed(&path, &mut now, text).unchanged);
    let mut more = now.clone();
    more.message_mut(text).unwrap().body.text = long_text(88_001);
    assert!(save(&path, &more).is_err());
    fs::remove_file(&dir).unwrap();
    save_changed(&path, &mut now, file);
    assert_eq!(fs::read(blob_file(&path, body.as_bytes())).unwrap(), body.as_bytes());
}

/// A part whose file is known to be damaged isn't let go of: the copy in memory is the only one.
#[test]
fn a_part_whose_file_is_damaged_is_not_let_go_of() {
    let mb = on_server(24, AccountKind::Exchange);
    let (text, _) = text_and_file(&mb);
    let tmp = Temp::new("lost-only-copy");
    let path = tmp.file();
    save(&path, &mb).unwrap();
    clear_cache();
    let now = opened_as(&path, Launch::default()).mailbox;
    let m = now.message(text).unwrap();
    let damaged = blob_file(&path, m.body.text.as_bytes());
    let mut bytes = fs::read(&damaged).unwrap();
    bytes[0] ^= 1;
    fs::write(&damaged, &bytes).unwrap();
    assert!(Content.fetch_fresh(&path, &Ref::of(m.body.text.as_bytes()).to_model()).is_err());
    assert!(evictable(&KeptNow::of(&path).unwrap(), text, m).is_none_or(|lean| lean.body.text == m.body.text));
    // And it is written over at the next save, though nobody changed the message.
    save(&path, &now).unwrap();
    assert_eq!(fs::read(&damaged).unwrap(), m.body.text.as_bytes());
}

/// The same of content found gone as the mailbox was opened: once its message has it again, a save
/// that couldn't write it is made up for by a later one, though nobody changes the message.
#[test]
fn content_found_gone_at_opening_is_written_once_its_folder_can_be() {
    let mb = on_server(24, AccountKind::Exchange);
    let (text, file) = text_and_file(&mb);
    let tmp = Temp::new("lost-opened-out-of-reach");
    let path = tmp.file();
    save(&path, &mb).unwrap();
    clear_cache();
    lose(&path, &mb, text, file);
    let mut now = opened_as(&path, Launch::default()).mailbox;
    let body = mb.message(text).unwrap().body.text.clone();
    assert!(still_lost(&path).contains(&Digest::of(body.as_bytes())), "found gone at the opening");
    // Its server sent it once more.
    now.messages.insert(text, mb.messages.get(&text).unwrap().clone());
    let dir = blob_dir(&path);
    let away = path.with_file_name("away");
    fs::rename(&dir, &away).unwrap();
    fs::write(&dir, b"x").unwrap();
    save_changed(&path, &mut now, text);
    fs::remove_file(&dir).unwrap();
    fs::rename(&away, &dir).unwrap();
    let other = *newest_first(&mb).iter().find(|id| **id != text && **id != file).unwrap();
    save_changed(&path, &mut now, other);
    assert_eq!(fs::read(blob_file(&path, body.as_bytes())).unwrap(), body.as_bytes());
}
