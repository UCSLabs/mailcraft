// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use std::time::{Duration, Instant, SystemTime};

use mailcraft_model::{Address, Attachment, Mailbox, Message};
use proptest::prelude::*;
use serde_json::{Value, json};

use super::helpers::{
    ELSEWHERE, SECRETS, Sealed, THEIRS, Temp, age, all_of, around, assert_is, assert_nothing_in_the_clear, back, backup_of, blob_file, block_files,
    body_outside, can_link, change, copy_with_folders, everything, exchange_headers, files, first_with, flipped, kept, link, linked, load, loaded,
    long_text, lose, mailbox, moved_away, newest_first, noise, on_server, open_at, opened_as, packs, peek, read_one, records, save_changed,
    secret_mailbox, shown, snapshot, stopped_at, swap, text_and_file, touch, turn_on, two, until, untouched, whole, with_exchange_headers,
    with_lines,
};
#[cfg(unix)]
use super::helpers::{Exchanged, exchanged, is_whole, lines, lines_in, named_too};
use super::*;

#[test]
fn names_are_sha256_and_nothing_else() {
    // FIPS 180-2's first test vector.
    let abc = Digest::of(b"abc");
    assert_eq!(abc.hex(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(Digest::parse(&abc.hex()), Some(abc));
    for bad in [
        "",
        "ba7816bf",
        "BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD",
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015a",
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015add",
        "../../../../../../../../../../../../../../../../../../../../etc/x",
        "..\\..\\..\\..\\..\\..\\..\\..\\..\\..\\..\\..\\..\\..\\..\\..\\..\\..\\..\\..\\..\\x",
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015a/",
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015a\u{0}",
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f2001é",
    ] {
        assert_eq!(Digest::parse(bad), None, "{bad:?}");
    }
    assert_eq!(blob_dir(Path::new("some/where/mailbox.mailcraft")), Path::new("some/where/mailbox.mailcraft.blobs"));
    assert!(is_temp_of("mailbox.mailcraft.412-1f3a-7.tmp", "mailbox.mailcraft"));
    for other in [
        "mailbox.mailcraft",
        "mailbox.mailcraft.tmp",
        "mailbox.mailcraft.412-zz-7.tmp",
        "mailbox.mailcraft.blobs",
        "ui.json",
        "mailbox.mailcraft.1-a-2-3.tmp",
    ] {
        assert!(!is_temp_of(other, "mailbox.mailcraft"), "{other}");
    }
}

#[test]
fn the_split_form_round_trips() {
    let tmp = Temp::new("round-trip");
    let path = tmp.file();
    let mut mb = mailbox(24);
    let saved = save(&path, &mb).unwrap();
    assert!(saved.bytes > 0 && saved.blobs > 0 && !saved.unchanged);

    // The mailbox file is format 5 and holds no content; each content file is named by the
    // SHA-256 of what is in it, in the folder of its first two digits.
    let head = fs::read(&path).unwrap();
    assert_eq!((&head[..16], &head[16..24]), (&b"MailCraft index\n"[..], &[5u8, 0, 0, 0, 0, 0, 0, 0][..]));
    assert!(saved.compacted && saved.bytes == head.len() as u64);
    let content: u64 = mb.messages.values().map(|m| m.size()).sum();
    assert!(saved.bytes < content / 4, "{} of {content}", saved.bytes);
    let blobs = files(&blob_dir(&path));
    assert_eq!(blobs.len(), saved.blobs);
    for (file, len) in &blobs {
        let name = file.file_name().unwrap().to_str().unwrap();
        let bytes = fs::read(file).unwrap();
        assert_eq!((Digest::of(&bytes).hex().as_str(), bytes.len() as u64), (name, *len));
        assert_eq!(file.parent().unwrap().file_name().unwrap().to_str().unwrap(), &name[..2]);
    }
    // What is small stays inside: 8 short texts, and the tiny attachment.
    let text = String::from_utf8_lossy(&head);
    assert!(text.contains("Short note 3.") && text.contains("\"data\":\"dGlueQ==\"") && !text.contains("Line 5 of message 1:"));
    // 16 long texts, 12 HTML bodies, 6 files and the shared one (once).
    assert_eq!(blobs.len(), 16 + 12 + 6 + 1);
    assert!(blob_file(&path, &noise(7, 40_000)).exists());
    // Mail is its owner's alone, where the system has a way of saying so.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |file: &Path| fs::metadata(file).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&path), mode(&blobs[0].0), mode(&blob_dir(&path)), mode(blobs[0].0.parent().unwrap())), (0o600, 0o600, 0o700, 0o700));
    }

    let mut opened = open(&path).unwrap();
    assert!(opened.split && opened.unavailable == 0);
    // Every attachment stays on disk until it is wanted, with its size known; the bodies, which
    // fit the budget, are in memory.
    assert_eq!(opened.deferred, 6 + 2);
    assert!(opened.mailbox.messages.values().all(|m| !m.body_is_kept() && m.attachments.iter().all(|a| a.is_loaded() == (a.size() <= INLINE_MAX))));
    assert_eq!(opened.mailbox.messages.values().map(|m| m.size()).sum::<u64>(), mb.messages.values().map(|m| m.size()).sum::<u64>());
    load(&path, &mut opened);
    assert!(opened.mailbox == mb);
    // The file two messages carry is in memory once.
    let shared: Vec<_> = opened.mailbox.messages.values().flat_map(|m| &m.attachments).filter(|a| a.name == "shared.pdf").collect();
    assert_eq!(shared.len(), 2);
    assert!(Arc::ptr_eq(&shared[0].data, &shared[1].data));

    // Changes of every kind arrive: a flag, a body, the bytes of an attachment, a message gone.
    let ids: Vec<Id> = mb.messages.keys().copied().collect();
    mb.message_mut(ids[0]).unwrap().read = true;
    mb.message_mut(ids[1]).unwrap().body.text = long_text(77);
    Arc::make_mut(&mut mb.message_mut(ids[4]).unwrap().attachments[0].data)[0] ^= 0xff;
    mb.messages.remove(&ids[2]);
    let again = save(&path, &mb).unwrap();
    assert_eq!(again.blobs, 2, "{again:?}");
    assert!(whole(&path) == mb);
    // Saving the same state again writes nothing at all.
    assert_eq!(save(&path, &mb).unwrap(), Saved { unchanged: true, ..Saved::default() });
}

/// An account a newer MailCraft added goes into the mailbox file as its file had it, in the first
/// save and in every one after it, and a mailbox opened and saved as it is isn't written at all.
#[test]
fn an_account_a_newer_version_added_is_saved_as_its_file_had_it() {
    let tmp = Temp::new("newer-account");
    let path = tmp.file();
    let mut mb = mailbox(3);
    let newer = mb.add_account(mailcraft_model::Account { email: "ada@jmap.example".into(), ..Default::default() });
    let mut file = serde_json::to_value(&mb).unwrap();
    let written = json!({
        "id": newer,
        "name": "ada@jmap.example",
        "email": "ada@jmap.example",
        "kind": "fromANewerVersion",
        "settings": {"session": "https://jmap.example/.well-known/jmap", "auth": "bearer"},
        "comesLater": [1, 2.5, {"deep": null}],
    });
    *file["accounts"].as_array_mut().unwrap().iter_mut().find(|a| a["id"] == newer).unwrap() = written.clone();
    let mb: Mailbox = serde_json::from_value(file).unwrap();
    let account = |mb: &Mailbox| serde_json::to_value(mb).unwrap()["accounts"].as_array().unwrap().iter().find(|a| a["id"] == newer).cloned();
    save(&path, &mb).unwrap();
    assert!(String::from_utf8_lossy(&fs::read(&path).unwrap()).contains(r#""comesLater":[1,2.5,{"deep":null}]"#));
    let back = whole(&path);
    assert!(back == mb);
    assert_eq!(account(&back), Some(written.clone()));
    let opened = open(&path).unwrap();
    assert!(save(&path, &opened.mailbox).unwrap().unchanged);
    let mut changed = whole(&path);
    let first = *changed.messages.keys().next().unwrap();
    changed.message_mut(first).unwrap().read = true;
    assert!(!save(&path, &changed).unwrap().unchanged);
    assert!(whole(&path) == changed);
    assert_eq!(account(&whole(&path)), Some(written));
}

#[test]
fn what_was_worked_out_for_a_message_is_never_used_for_another_state_of_it() {
    // A save remembers what each message came to, by where the message is in memory. Nothing
    // else holds these messages (no undo history, no snapshot), so every change below could be
    // made in place, in the very memory the last save looked at; each must still be seen.
    let tmp = Temp::new("identity");
    let path = tmp.file();
    let mut mb = mailbox(16);
    let ids: Vec<Id> = mb.messages.keys().copied().collect();
    save(&path, &mb).unwrap();
    assert!(peek(&path) == mb);
    let changes: [&dyn Fn(&mut Mailbox); 7] = [
        &|mb| mb.message_mut(ids[0]).unwrap().read = true,
        &|mb| mb.message_mut(ids[1]).unwrap().body.text.push_str("One more line.\n"),
        &|mb| mb.message_mut(ids[2]).unwrap().body.html = None,
        // The bytes of an attachment, and of one two messages share (only one of them changes).
        &|mb| Arc::make_mut(&mut mb.message_mut(ids[4]).unwrap().attachments[0].data)[7] ^= 0xff,
        &|mb| Arc::make_mut(&mut mb.message_mut(ids[5]).unwrap().attachments[0].data).truncate(30_000),
        // Another message under the same number.
        &|mb| {
            let other = Message { id: ids[8], subject: "Somebody else".into(), ..mb.message(ids[9]).unwrap().clone() };
            *mb.message_mut(ids[8]).unwrap() = other;
        },
        // A message gone and one with its number back.
        &|mb| {
            let mut back = mb.messages.remove(&ids[12]).unwrap();
            Arc::make_mut(&mut back).body.text = long_text(4242);
            mb.messages.insert(ids[12], back);
        },
    ];
    for (n, change) in changes.iter().enumerate() {
        let before = serde_json::to_vec(&mb).unwrap();
        change(&mut mb);
        assert!(serde_json::to_vec(&mb).unwrap() != before, "change {n} changed nothing");
        save(&path, &mb).unwrap();
        assert!(peek(&path) == mb, "change {n}");
    }
    // The file two messages shared: one of them has the shorter one now, the other the whole.
    let shared = |mb: &Mailbox, id: Id| mb.message(id).unwrap().attachments.iter().find(|a| a.name == "shared.pdf").unwrap().data.len();
    assert_eq!((shared(&mb, ids[1]), shared(&mb, ids[5])), (40_000, 30_000));
}

#[test]
fn an_old_single_file_opens_and_becomes_the_split_form_on_the_next_save() {
    let tmp = Temp::new("upgrade");
    let path = tmp.file();
    let mut mb = mailbox(12);
    fs::write(&path, crate::io::write_mailbox(&mb).unwrap()).unwrap();
    let before = fs::read(&path).unwrap();

    assert!(crate::io::open_path(&path).unwrap() == mb);
    let opened = open(&path).unwrap();
    assert!(!opened.split && opened.unavailable == 0 && opened.mailbox == mb);
    // A mailbox nobody changed since it was opened is not rewritten, in whichever form it is
    // (a session's snapshots of it are the same mailbox).
    assert!(save(&path, &opened.mailbox).unwrap().unchanged && save(&path, &opened.mailbox.clone()).unwrap().unchanged);
    assert_eq!(fs::read(&path).unwrap(), before);
    assert!(!blob_dir(&path).exists());

    // The first change takes it to the new form.
    let id = *mb.messages.keys().next().unwrap();
    mb.message_mut(id).unwrap().read = true;
    let saved = save(&path, &mb).unwrap();
    assert!(saved.blobs > 0 && (saved.bytes as usize) < before.len() / 4);
    let mut reopened = open(&path).unwrap();
    load(&path, &mut reopened);
    assert!(reopened.split && reopened.mailbox == mb);
    // The file as it was is kept beside it, whole.
    assert_eq!(fs::read(tmp.0.join("mailbox.mailcraft.format1")).unwrap(), before);
    // The file alone is no longer the whole mailbox, and says so instead of opening empty.
    let alone = crate::io::read_mailbox(&fs::read(&path).unwrap()).unwrap_err();
    assert!(alone.contains("folder beside it"), "{alone}");
    assert_eq!(crate::io::Format::detect("whatever", &fs::read(&path).unwrap()), Some(crate::io::Format::Mailbox));
    // A format from the future is refused in both.
    fs::write(&path, br#"{"version":3}"#).unwrap();
    assert!(open(&path).unwrap_err().contains("newer MailCraft"));
    assert!(crate::io::read_mailbox(br#"{"version":3}"#).unwrap_err().contains("newer MailCraft"));
}

#[test]
fn a_save_after_a_read_mark_writes_the_mailbox_file_and_nothing_else() {
    // The point of the whole arrangement: what a save costs is what changed. 400 messages with
    // 48 MB of attachments; were everything written each time, the second save would write
    // some 65 MB.
    let tmp = Temp::new("cost");
    let path = tmp.file();
    let mut mb = mailbox(400);
    let inbox = mb.inbox().unwrap();
    for i in 0..24 {
        let file = Attachment::new(format!("scan-{i}.pdf"), "application/pdf", noise(i + 5_000, 2_000_000));
        mb.add_message(Message { folder: inbox, subject: format!("Scan {i}"), attachments: vec![file], ..Default::default() }).unwrap();
    }
    let content: u64 = mb.messages.values().map(|m| m.size()).sum();
    let t = Instant::now();
    let first = save(&path, &mb).unwrap();
    let first_took = t.elapsed();
    assert!(first.blob_bytes > 48_000_000 && first.blob_bytes <= content);
    let before = files(&blob_dir(&path));
    let stamps = |list: &[(PathBuf, u64)]| list.iter().map(|(f, _)| fs::metadata(f).unwrap().modified().unwrap()).collect::<Vec<_>>();
    let written = stamps(&before);

    // Three messages read one after another, saved each time (the quickest counts: a busy
    // machine can hold any one save up).
    let mut quickest = Duration::MAX;
    for _ in 0..3 {
        let id = first_with(&mb, |m| !m.read && !m.attachments.is_empty());
        mb.message_mut(id).unwrap().read = true;
        let t = Instant::now();
        let again = save(&path, &mb).unwrap();
        quickest = quickest.min(t.elapsed());
        // No content file is written, and the mailbox file is a sliver of the content.
        assert_eq!((again.blobs, again.blob_bytes), (0, 0));
        assert!(again.bytes > 0 && again.bytes < 1_000_000 && again.bytes < content / 50, "{again:?} of {content}");
    }
    // Nor is one touched.
    let after = files(&blob_dir(&path));
    assert_eq!((&after, stamps(&after)), (&before, written));
    // Generous: it is hundreds of times quicker, and a second is far more than it ever takes.
    assert!(quickest < Duration::from_secs(1) && quickest < first_took, "{quickest:?} against {first_took:?}");
    assert!(whole(&path) == mb);

    // New mail costs its own content: one more message, one more content file.
    let file = Attachment::new("new.pdf", "application/pdf", noise(9_999, 300_000));
    mb.add_message(Message { folder: inbox, subject: "New".into(), attachments: vec![file], ..Default::default() }).unwrap();
    let third = save(&path, &mb).unwrap();
    assert_eq!((third.blobs, third.blob_bytes), (1, 300_000));
    // Moving every message to another folder changes them all, and still writes no content.
    let archive = mb.folders.iter().find(|f| f.kind == mailcraft_model::FolderKind::Archive).unwrap().id;
    for id in mb.messages.keys().copied().collect::<Vec<_>>() {
        mb.move_message(id, archive).unwrap();
    }
    assert_eq!(save(&path, &mb).unwrap().blobs, 0);
    assert!(whole(&path) == mb);
}

#[test]
fn a_crash_leaves_the_old_state_or_the_new() {
    let tmp = Temp::new("crash");
    let path = tmp.file();
    let old = mailbox(12);
    save(&path, &old).unwrap();
    let old_file = fs::read(&path).unwrap();

    // Stopped while writing the new mailbox file: the half of it is in a temporary file beside
    // the old one, which nobody reads.
    let half = tmp.0.join(format!("mailbox.mailcraft.{}-1f-0.tmp", std::process::id()));
    fs::write(&half, &old_file[..old_file.len() / 2]).unwrap();
    let stray = blob_dir(&path).join("ab").join(format!("{}.77-2e-1.tmp", "ab".repeat(32)));
    fs::create_dir_all(stray.parent().unwrap()).unwrap();
    fs::write(&stray, b"half a content file").unwrap();
    let mut opened = open(&path).unwrap();
    load(&path, &mut opened);
    assert!(opened.mailbox == old && opened.unavailable == 0);

    // Stopped after the new content was written and before the mailbox file was renamed over:
    // the old file is there, and everything it names still is.
    let mut new = old.clone();
    let inbox = new.inbox().unwrap();
    let extra = noise(31, 70_000);
    new.add_message(Message {
        folder: inbox,
        attachments: vec![Attachment::new("new.bin", "application/octet-stream", extra.clone())],
        ..Default::default()
    })
    .unwrap();
    save(&path, &new).unwrap();
    assert!(whole(&path) == new);
    fs::write(&path, &old_file).unwrap();
    let mut opened = open(&path).unwrap();
    load(&path, &mut opened);
    assert!(opened.mailbox == old && opened.unavailable == 0);
    assert!(blob_file(&path, &extra).exists());

    // What the crash left goes with a sweep once it is old; nothing that is named does.
    assert_eq!(sweep(&path, GRACE).unwrap().removed, 0);
    for file in [&half, &stray, &blob_file(&path, &extra)] {
        age(file, Duration::from_secs(3600));
    }
    let swept = sweep(&path, GRACE).unwrap();
    assert_eq!(swept.removed, 3, "{swept:?}");
    assert!(!half.exists() && !stray.exists() && !blob_file(&path, &extra).exists());
    assert!(whole(&path) == old);

    // A mailbox file cut short (written in place by something else) is refused, not opened as
    // an empty mailbox for the next save to write over.
    // (Its first save is all of it: half of that is no save at all.)
    fs::write(&path, &old_file[..old_file.len() / 2]).unwrap();
    assert!(open(&path).unwrap_err().contains("no save in it was finished"));
    assert!(sweep(&path, Duration::ZERO).is_err());
    assert_eq!(files(&blob_dir(&path)).len(), swept.kept);
    // The same of one self-contained file.
    let single = crate::io::write_mailbox(&old).unwrap();
    fs::write(&path, &single[..single.len() / 2]).unwrap();
    assert!(open(&path).unwrap_err().contains("isn't a MailCraft mailbox"));
    fs::write(&path, &old_file).unwrap();
    assert!(whole(&path) == old);
}

#[test]
fn a_mailbox_kept_elsewhere_through_a_link_stays_there() {
    let tmp = Temp::new("linked");
    let real = tmp.0.join("elsewhere").join("real.mailcraft");
    fs::create_dir_all(real.parent().unwrap()).unwrap();
    let mut mb = mailbox(8);
    save(&real, &mb).unwrap();
    let path = tmp.file();
    if !link(&real, &path) {
        eprintln!("links to files can't be made here");
        return;
    }
    // Opened and saved through the link, the mailbox file and its content are where the link
    // leads, and the link is still a link.
    assert!(whole(&path) == mb);
    let inbox = mb.inbox().unwrap();
    let extra = noise(61, 20_000);
    mb.add_message(Message {
        folder: inbox,
        attachments: vec![Attachment::new("x.bin", "application/octet-stream", extra.clone())],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(save(&path, &mb).unwrap().blobs, 1);
    assert!(fs::symlink_metadata(&path).unwrap().file_type().is_symlink() && !blob_dir(&path).exists());
    assert!(blob_file(&real, &extra).is_file());
    assert!(whole(&real) == mb && whole(&path) == mb);
    assert_eq!(sweep(&path, Duration::ZERO).unwrap().removed, 0);
    // One self-contained file written through the link lands there too.
    save_single(&path, &mb).unwrap();
    assert!(fs::symlink_metadata(&path).unwrap().file_type().is_symlink());
    assert!(crate::io::read_mailbox(&fs::read(&real).unwrap()).unwrap() == mb);
}

/// A link to a mailbox file not made yet (a mailbox started through a link) leads there too: the
/// first save makes the file where the link leads, and the link stays a link. The lock taken
/// through the link before the file was there is the one the file's own name takes (#2432).
#[test]
fn a_link_to_a_mailbox_not_made_yet_leads_there() {
    let tmp = Temp::new("linked-ahead");
    let real = tmp.0.join("elsewhere").join("real.mailcraft");
    fs::create_dir_all(real.parent().unwrap()).unwrap();
    let path = tmp.file();
    // (Relative, as a link made by hand often is: from the link's folder.)
    if !link(Path::new("elsewhere/real.mailcraft"), &path) {
        eprintln!("links to files can't be made here");
        return;
    }
    let held = crate::mailbox_lock::lock(&path).unwrap();
    assert!(held.is_some());
    let mb = mailbox(8);
    save(&path, &mb).unwrap();
    assert!(fs::symlink_metadata(&path).unwrap().file_type().is_symlink(), "still a link");
    assert!(whole(&real) == mb && whole(&path) == mb);
    assert_eq!(crate::mailbox_lock::lock(&real).unwrap_err(), crate::mailbox_lock::Taken);
    drop(held);
    // (Links that go round lead nowhere: the link itself, as before.)
    let (a, b) = (tmp.0.join("a.mailcraft"), tmp.0.join("b.mailcraft"));
    if link(&b, &a) && link(&a, &b) {
        assert_eq!(resolve(&a), a);
    }
}

#[test]
fn a_hostile_content_folder_costs_only_the_content_it_spoiled() {
    let tmp = Temp::new("hostile");
    let path = tmp.file();
    let mut mb = Mailbox::with_local_account("Avery Quinn", "avery@example.org");
    let inbox = mb.inbox().unwrap();
    // One message per attack, each with a file of its own; the last is left alone.
    let content: Vec<Vec<u8>> = (0..8).map(|i| noise(i + 40, 9_000 + i as usize)).collect();
    let mut ids = Vec::new();
    for (i, bytes) in content.iter().enumerate() {
        let file = Attachment::new(format!("{i}.bin"), "application/octet-stream", bytes.clone());
        ids.push(mb.add_message(Message { folder: inbox, subject: format!("{i}"), attachments: vec![file], ..Default::default() }).unwrap());
    }
    save(&path, &mb).unwrap();
    let at = |i: usize| blob_file(&path, &content[i]);
    let outside = tmp.0.join("outside");
    fs::create_dir_all(&outside).unwrap();

    // 0: other content under the name, of the same length. 1: of another length.
    fs::write(at(0), noise(999, content[0].len())).unwrap();
    fs::write(at(1), b"short").unwrap();
    // 2: a huge file (never read: its length is wrong before a byte is looked at).
    fs::OpenOptions::new().write(true).open(at(2)).unwrap().set_len(200 << 20).unwrap();
    // 3: a folder where the file should be.
    fs::remove_file(at(3)).unwrap();
    fs::create_dir(at(3)).unwrap();
    // 4: a link to a file elsewhere, even one with the right content.
    fs::write(outside.join("copy"), &content[4]).unwrap();
    fs::remove_file(at(4)).unwrap();
    let linked_file = link(&outside.join("copy"), &at(4));
    // 5: its folder of two digits is a link to a folder elsewhere that has the file.
    let sub = at(5).parent().unwrap().to_path_buf();
    let elsewhere = outside.join(sub.file_name().unwrap());
    fs::rename(&sub, &elsewhere).unwrap();
    let linked_dir = link(&elsewhere, &sub);
    // 6: gone.
    fs::remove_file(at(6)).unwrap();
    // And things that aren't ours at all.
    fs::write(blob_dir(&path).join("README.txt"), b"hello").unwrap();
    fs::create_dir_all(blob_dir(&path).join("zz").join("deeper")).unwrap();
    fs::write(blob_dir(&path).join("ab").join("not-a-name"), b"x").unwrap_or(());

    let t = Instant::now();
    let opened = open(&path).unwrap();
    assert!(t.elapsed() < Duration::from_secs(20));
    // Six are seen to be missing by a look at the file; the one with other content under the
    // right name and length is found out when it is read.
    assert_eq!((opened.unavailable, opened.deferred), (6, 2));
    for (i, id) in ids.iter().enumerate() {
        let a = &opened.mailbox.message(*id).unwrap().attachments[0];
        assert_eq!((a.name.as_str(), a.data.as_slice(), a.size()), (format!("{i}.bin").as_str(), &[][..], content[i].len()));
        let fetched = fetch(&path, &a.kept.unwrap());
        assert_eq!(fetched.ok().as_deref().map(Vec::as_slice), if i == 7 { Some(content[7].as_slice()) } else { None }, "attachment {i}");
    }
    if !linked_file || !linked_dir {
        eprintln!("links can't be made here: file {linked_file}, folder {linked_dir} (those two read as missing instead)");
    }

    // Saving new content never goes through the link: the folder becomes one of ours again, and
    // nothing new appears where the link pointed.
    let elsewhere_before = files(&outside);
    let mut next = opened.mailbox.clone();
    let digits = sub.file_name().unwrap().to_str().unwrap().to_string();
    let fresh = (0u64..).map(|n| noise(n + 70_000, 5_000)).find(|b| Digest::of(b).hex().starts_with(&digits)).unwrap();
    next.add_message(Message {
        folder: inbox,
        attachments: vec![Attachment::new("fresh.bin", "application/octet-stream", fresh.clone())],
        ..Default::default()
    })
    .unwrap();
    save(&path, &next).unwrap();
    assert_eq!(files(&outside), elsewhere_before);
    assert!(fs::symlink_metadata(&sub).unwrap().file_type().is_dir() && blob_file(&path, &fresh).is_file());
    // What was spoiled stays named (it may come back), the rest round-trips, and a sweep takes
    // nothing that is named or isn't ours.
    let again = open(&path).unwrap();
    assert_eq!(again.unavailable, 6);
    let newest = &again.mailbox.messages.values().last().unwrap().attachments[0];
    assert_eq!(fetch(&path, &newest.kept.unwrap()).unwrap().as_slice(), fresh.as_slice());
    sweep(&path, Duration::ZERO).unwrap();
    assert!(blob_dir(&path).join("README.txt").exists() && blob_dir(&path).join("zz").join("deeper").is_dir() && at(7).is_file());
    assert_eq!(fs::read(outside.join("copy")).unwrap(), content[4]);
}

#[test]
fn a_hostile_mailbox_file_names_nothing_outside_its_folder() {
    let tmp = Temp::new("names");
    let path = tmp.file();
    let mut mb = Mailbox::with_local_account("Avery Quinn", "avery@example.org");
    let inbox = mb.inbox().unwrap();
    let secret = noise(1, 4_000);
    fs::write(tmp.0.join("secret"), &secret).unwrap();
    let file = Attachment::new("a.bin", "application/octet-stream", noise(2, 4_000));
    let id = mb
        .add_message(Message {
            folder: inbox,
            attachments: vec![file.clone(), file],
            body: mailcraft_model::Body { text: long_text(1), html: None },
            ..Default::default()
        })
        .unwrap();
    // A mailbox file of format 2, as the program before this one wrote it.
    save_v2(&path, &mb);
    let good: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let real = good["blobs"][id.to_string()]["text"][0].as_str().unwrap().to_string();
    let abs = tmp.0.join("secret").to_string_lossy().to_string();

    // Names that are paths, lengths that are lies, entries for messages that aren't there, more
    // attachments than the message has: each costs that content and nothing else.
    let attacks = [
        json!({"text": ["../secret", 4000], "attachments": [["..\\secret", 4000], [abs, 4000]]}),
        json!({"text": [real.to_uppercase(), 6000], "attachments": [[format!("{real}/../../secret"), 4000], ["", 0]]}),
        json!({"text": [real, 18446744073709551615u64], "attachments": [[real, 0], [real, 1u64 << 40]]}),
        json!({"text": [real, 6000], "html": [real, 6000], "attachments": vec![json!([real, 6000]); 5000]}),
        json!({"attachments": vec![Value::Null; 100_000]}),
    ];
    for (n, attack) in attacks.iter().enumerate() {
        let mut bad = good.clone();
        bad["blobs"][id.to_string()] = attack.clone();
        bad["blobs"]["4242"] = json!({"text": ["../secret", 4000]});
        bad["blobs"]["18446744073709551615"] = attack.clone();
        fs::write(&path, serde_json::to_vec(&bad).unwrap()).unwrap();
        let opened = open(&path).unwrap_or_else(|e| panic!("attack {n}: {e}"));
        let m = opened.mailbox.message(id).unwrap();
        assert_eq!(m.attachments.len(), 2, "attack {n}");
        for part in [m.body.text.as_bytes(), m.body.html.as_deref().unwrap_or("").as_bytes(), &m.attachments[0].data, &m.attachments[1].data] {
            assert!(part != secret.as_slice() && part.len() <= 6000, "attack {n}");
        }
        // Saving what was opened is safe too, and writes nothing outside the folder but the
        // file it takes the place of, kept.
        let mut changed = opened.mailbox.clone();
        changed.message_mut(id).unwrap().read ^= true;
        save(&path, &changed).unwrap();
        let kept = tmp.0.join("mailbox.mailcraft.format2");
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(&kept).unwrap()).unwrap(), bad, "attack {n}");
        fs::remove_file(&kept).unwrap();
        assert_eq!(files(&tmp.0).iter().filter(|(f, _)| !f.starts_with(blob_dir(&path))).count(), 2, "attack {n}");
        assert!(open(&path).unwrap().mailbox == changed, "attack {n}");
    }
    // `blobs` that isn't what it should be is a damaged file: refused, never guessed at.
    for junk in [json!(5), json!([1, 2]), json!({"1": 5}), json!({"1": {"text": "x"}}), json!({"1": {"attachments": {"a": 1}}}), json!({"x": {}})] {
        let mut bad = good.clone();
        bad["blobs"] = junk.clone();
        fs::write(&path, serde_json::to_vec(&bad).unwrap()).unwrap();
        assert!(open(&path).unwrap_err().contains("damaged"), "{junk}");
        assert!(sweep(&path, Duration::ZERO).is_err(), "{junk}");
    }
    assert_eq!(fs::read(tmp.0.join("secret")).unwrap(), secret);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Whatever a mailbox file and its content folder hold, opening, saving and sweeping end in
    /// a mailbox or an error.
    #[test]
    fn arbitrary_files_never_panic(file in proptest::collection::vec(any::<u8>(), 0..400), blobs in "[\\[\\]{}\",:0-9a-f ntxehml.]{0,120}", content in proptest::collection::vec(any::<u8>(), 0..64)) {
        let tmp = Temp::new("arbitrary");
        let path = tmp.file();
        let dir = blob_dir(&path);
        fs::create_dir_all(dir.join("ab")).unwrap();
        fs::write(dir.join("ab").join(Digest::of(&content).hex()), &content).unwrap();
        for bytes in [file.clone(), format!("{{\"version\":2,\"messages\":{{\"1\":{{\"attachments\":[{{}}]}}}},\"blobs\":{blobs}}}").into_bytes()] {
            fs::write(&path, &bytes).unwrap();
            if let Ok(opened) = open(&path) {
                prop_assert!(opened.mailbox.clone().repair().is_empty());
                let _ = save(&path, &opened.mailbox);
            }
            let _ = sweep(&path, Duration::ZERO);
            let _ = crate::io::read_mailbox(&bytes);
        }
    }
}

#[test]
fn a_sweep_takes_only_what_nothing_names_and_only_when_it_is_old() {
    let tmp = Temp::new("sweep");
    let path = tmp.file();
    let mut mb = mailbox(12);
    let inbox = mb.inbox().unwrap();
    let (kept, dropped) = (noise(11, 30_000), noise(12, 30_000));
    let keeper = Attachment::new("kept.bin", "application/octet-stream", kept.clone());
    mb.add_message(Message { folder: inbox, attachments: vec![keeper], ..Default::default() }).unwrap();
    let goner = Attachment::new("dropped.bin", "application/octet-stream", dropped.clone());
    let going = mb.add_message(Message { folder: inbox, attachments: vec![goner], ..Default::default() }).unwrap();
    save(&path, &mb).unwrap();
    let all = files(&blob_dir(&path)).len();
    // Nothing is unnamed yet, however old it is.
    for (file, _) in files(&blob_dir(&path)) {
        age(&file, Duration::from_secs(86_400));
    }
    assert_eq!(sweep(&path, GRACE).unwrap(), Swept { removed: 0, bytes: 0, kept: all });

    // The message goes; its content is unnamed from the next save on.
    let with_it = mb.clone();
    mb.messages.remove(&going);
    save(&path, &mb).unwrap();
    assert!(blob_file(&path, &dropped).exists());
    // Written a moment ago (a save in flight looks just like this): left alone.
    age(&blob_file(&path, &dropped), Duration::from_secs(30));
    assert_eq!(sweep(&path, GRACE).unwrap().removed, 0);
    // A clock that was wrong: a time in the future is no age.
    fs::OpenOptions::new()
        .write(true)
        .open(blob_file(&path, &dropped))
        .unwrap()
        .set_modified(SystemTime::now() + Duration::from_secs(86_400))
        .unwrap();
    assert_eq!(sweep(&path, Duration::ZERO).unwrap().removed, 0);
    // Old enough: it goes, and only it.
    age(&blob_file(&path, &dropped), Duration::from_secs(3600));
    assert_eq!(sweep(&path, GRACE).unwrap(), Swept { removed: 1, bytes: 30_000, kept: all - 1 });
    assert!(!blob_file(&path, &dropped).exists() && blob_file(&path, &kept).exists());
    assert!(whole(&path) == mb);

    // The message comes back (an undo): its content is written again from memory, though this
    // program had written it once already.
    let saved = save(&path, &with_it).unwrap();
    assert_eq!((saved.blobs, saved.blob_bytes), (1, 30_000));
    assert!(whole(&path) == with_it);
    // Content that is there but unnamed and old gets its time renewed when a save names it
    // again, so a sweep that began before the save can't take it from under the new file.
    save(&path, &mb).unwrap();
    age(&blob_file(&path, &dropped), Duration::from_secs(86_400));
    assert_eq!(save(&path, &with_it).unwrap().blobs, 0);
    assert_eq!(sweep(&path, GRACE).unwrap().removed, 0);
    save(&path, &mb).unwrap();
    assert_eq!(sweep(&path, GRACE).unwrap().removed, 0, "renewed a moment ago");

    // One self-contained file beside a content folder (a copy saved over the mailbox): what the
    // folder holds isn't this file's to judge.
    save_single(&path, &mb).unwrap();
    for (file, _) in files(&blob_dir(&path)) {
        age(&file, Duration::from_secs(86_400));
    }
    assert_eq!(sweep(&path, Duration::ZERO).unwrap(), Swept::default());
    assert_eq!(files(&blob_dir(&path)).len(), all);
    // No mailbox file, no sweep.
    fs::remove_file(&path).unwrap();
    assert!(sweep(&path, Duration::ZERO).is_err());
    assert_eq!(files(&blob_dir(&path)).len(), all);
}

#[test]
fn of_two_saves_racing_the_newer_state_wins() {
    let tmp = Temp::new("race");
    let path = tmp.file();
    let old = mailbox(8);
    let mut new = old.clone();
    let inbox = new.inbox().unwrap();
    new.add_message(Message {
        folder: inbox,
        attachments: vec![Attachment::new("n.bin", "application/octet-stream", noise(3, 50_000))],
        ..Default::default()
    })
    .unwrap();
    // Handed over in this order, arriving at the disk in the other.
    let (first, second) = (next_seq(), next_seq());
    assert!(save_as_of(&path, &new, second).unwrap().bytes > 0);
    assert!(save_as_of(&path, &old, first).unwrap().unchanged);
    assert!(whole(&path) == new);

    // Two threads saving two states over and over, a third reading what is on disk the way
    // another program would (no lock): the mailbox file always parses and everything it names
    // is there, whole.
    let stop = AtomicBool::new(false);
    let seen = std::thread::scope(|scope| {
        let writers: Vec<_> = [&old, &new]
            .into_iter()
            .map(|state| {
                scope.spawn(|| {
                    for _ in 0..40 {
                        save(&path, state).unwrap();
                    }
                })
            })
            .collect();
        let reader = scope.spawn(|| {
            let mut seen = 0;
            let t = Instant::now();
            // At least one look, however late the reader gets a turn on a busy machine (#75: the
            // writers could be done before it had looked at all), and never a wait without end.
            while seen == 0 || !stop.load(Ordering::Relaxed) {
                assert!(t.elapsed() < Duration::from_secs(60), "the mailbox file couldn't be read");
                // (Where a file being replaced can't be opened that instant, look again.)
                let Ok(bytes) = fs::read(&path) else { continue };
                // Read as far as its last commit (an append may be under way).
                let replayed = index::replay(&bytes[..], bytes.len() as u64).unwrap();
                assert!(replayed.rest.is_some());
                for item in replayed.items.values().filter(|item| !item.refs().is_empty()) {
                    let wire: WireParts = serde_json::from_slice(item.refs()).unwrap();
                    for r in wire.text.iter().chain(&wire.html).chain(wire.attachments.iter().flatten()).filter_map(parse_ref) {
                        assert!(get(&blob_dir(&path), &r, &Folders::new()).is_some(), "{r:?}");
                    }
                }
                seen += 1;
            }
            seen
        });
        for w in writers {
            w.join().unwrap();
        }
        stop.store(true, Ordering::Relaxed);
        reader.join().unwrap()
    });
    assert!(seen > 0);
    let mut last = open(&path).unwrap();
    load(&path, &mut last);
    assert!(last.unavailable == 0 && (last.mailbox == old || last.mailbox == new));
    // No temporary file is left anywhere.
    assert!(files(&tmp.0).iter().all(|(f, _)| f.extension().is_none_or(|e| e != "tmp")));
}

#[test]
fn the_saver_writes_in_the_background_coalesces_and_flushes() {
    let tmp = Temp::new("saver");
    let path = tmp.file();
    let woken = Arc::new(AtomicUsize::new(0));
    let count = woken.clone();
    let saver = Saver::spawn(move || {
        count.fetch_add(1, Ordering::Relaxed);
    })
    .unwrap();
    assert!(!followed(&path));
    let mut mb = mailbox(8);
    let ids: Vec<Id> = mb.messages.keys().copied().collect();

    // Whoever hands a state in never waits for the disk: with the file held (as a slow disk
    // would hold it), handing in five states takes no time, the first is being written, and of
    // the four behind it only the newest is kept.
    let held = shared(&path);
    let gate = lock(&held.state);
    let t = Instant::now();
    saver.submit(&path, &mb, 1);
    until(|| lock(&saver.queue.jobs).writing.is_some());
    let mut states = vec![mb.clone()];
    for rev in 2..=5 {
        mb.message_mut(ids[rev as usize]).unwrap().read = true;
        saver.submit(&path, &mb, rev);
        states.push(mb.clone());
    }
    // The same state again (the window asks until it hears back) changes nothing.
    saver.submit(&path, &mb, 5);
    assert!(t.elapsed() < Duration::from_secs(5));
    assert!(followed(&path) && saver.reports().is_empty() && !path.exists());
    {
        let jobs = lock(&saver.queue.jobs);
        assert_eq!((jobs.writing.clone(), jobs.waiting.len(), jobs.waiting[0].rev), (Some((path.clone(), 1)), 1, 5));
    }
    drop(gate);

    // Flushing waits for both; two states were written, the first and the newest.
    saver.flush();
    let reports = saver.reports();
    assert_eq!(reports, [1, 5].map(|rev| SaveReport { path: path.clone(), rev, result: Ok(()) }));
    assert!(whole(&path) == mb);
    assert!(saver.reports().is_empty());

    // The window is woken once for each of the two, and once more when the sweep the first save
    // queued is over (it runs as soon as there is nothing to write, and holds the file's state
    // while it runs). Counted once that sweep is over, so the count doesn't depend on how soon
    // this thread gets to look (#138: waiting for two failed whenever the sweep was quicker).
    until(|| woken.load(Ordering::Relaxed) == 3);
    assert!(lock(&held.state).swept.is_some());

    // A state that gets to the disk after a newer one was written by somebody else (the Save
    // command, quitting) is dropped rather than written over it.
    let mut gate = lock(&held.state);
    saver.submit(&path, &states[0], 6);
    until(|| lock(&saver.queue.jobs).writing.is_some());
    mb.message_mut(ids[0]).unwrap().read = true;
    write_index(&mut gate, &path, &mb, &[], &held.progress).unwrap();
    gate.newest = next_seq();
    drop(gate);
    saver.flush();
    assert_eq!(saver.reports(), [SaveReport { path: path.clone(), rev: 6, result: Ok(()) }]);
    assert!(whole(&path) == mb);
    // Whichever of a save in the background and one in place comes first, the newer state stays.
    for rev in 7..12 {
        saver.submit(&path, &states[(rev % 5) as usize], rev);
        mb.message_mut(ids[6]).unwrap().read ^= true;
        save(&path, &mb).unwrap();
        saver.flush();
        assert!(whole(&path) == mb);
    }

    // A sweep asked for runs when there is nothing to write, and the thread ends with the saver.
    saver.sweep_later(&path);
    until(|| lock(&saver.queue.jobs).sweeps.is_empty());
    let queue = saver.queue.clone();
    drop(saver);
    until(|| Arc::strong_count(&queue) == 1);
}

#[test]
fn a_large_first_save_runs_in_the_background_says_how_far_it_has_got_and_is_whole() {
    let tmp = Temp::new("progress");
    let path = tmp.file();
    let mb = mailbox(240);
    // A slow disk: every step of saving this file takes a few milliseconds more.
    shared(&path).progress.pause_ms.store(5, Ordering::Relaxed);
    let saver = Saver::spawn(|| {}).unwrap();
    assert_eq!(saver.progress(), None);

    // Handing the mailbox in takes no time however long the writing takes, and handing the same
    // state in again (the window asks every few seconds until it hears back) copies nothing.
    let t = Instant::now();
    saver.submit(&path, &mb, 1);
    for _ in 0..50 {
        saver.submit(&path, &mb, 1);
    }
    assert!(t.elapsed() < Duration::from_millis(500), "{:?}", t.elapsed());
    assert!(lock(&saver.queue.jobs).waiting.len() <= 1);

    // Meanwhile it says how far it has got: through the messages, then the content files.
    let mut seen = Vec::new();
    let t = Instant::now();
    while let Some(p) = saver.progress() {
        assert!(t.elapsed() < Duration::from_secs(60), "the save never ended");
        assert!(p.done <= p.total);
        seen.push(p);
        std::thread::sleep(Duration::from_millis(5));
    }
    let midway = |stage: SaveStage| seen.iter().any(|p| p.stage == stage && p.done > 0 && p.done < p.total);
    assert!(midway(SaveStage::Messages) && midway(SaveStage::Content), "{seen:?}");
    assert!(seen.iter().filter(|p| p.stage == SaveStage::Messages).all(|p| p.total == 240));
    // The time the save has been at it only grows. A sweep that follows it is timed from its own
    // start (review of R6.3: counting it in failed this under load).
    let saving: Vec<&SaveProgress> = seen.iter().filter(|p| p.stage != SaveStage::Sweeping).collect();
    assert!(saving.windows(2).all(|w| w[1].millis >= w[0].millis || w[1].stage == SaveStage::Waiting), "{seen:?}");
    assert!(seen.iter().skip_while(|p| p.stage != SaveStage::Sweeping).all(|p| p.stage == SaveStage::Sweeping), "{seen:?}");
    // And the file is whole.
    assert_eq!(saver.reports(), [SaveReport { path: path.clone(), rev: 1, result: Ok(()) }]);
    assert!(whole(&path) == mb);
}

#[test]
fn a_sweep_keeps_the_saver_busy_until_it_is_done() {
    // Review of R6.3: a sweep holds the file from start to end, as a save does. Had the saver
    // said nothing was going on meanwhile, the window would have run a File › Open that waited
    // for it into the sweep, given up after two seconds, and the Open would have been lost.
    let tmp = Temp::new("sweep-busy");
    let path = tmp.file();
    save(&path, &mailbox(4)).unwrap();
    let saver = Saver::spawn(|| {}).unwrap();
    assert_eq!(saver.progress(), None);

    // A sweep of a large content folder, held here at its start: busy, and says what it is at.
    let held = shared(&path);
    let gate = lock(&held.state);
    saver.sweep_later(&path);
    let p = saver.progress().unwrap();
    assert_eq!((p.stage, p.done, p.total), (SaveStage::Sweeping, 0, 0));
    let t = Instant::now();
    while lock(&saver.queue.jobs).sweeping.is_none() {
        assert!(t.elapsed() < Duration::from_secs(10), "the sweep never began");
        std::thread::sleep(Duration::from_millis(2));
    }
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(saver.progress().map(|p| p.stage), Some(SaveStage::Sweeping));
    assert!(saver.progress().unwrap().millis >= 20);

    // Done: free again, and the file can be written straight away.
    drop(gate);
    let t = Instant::now();
    while saver.progress().is_some() {
        assert!(t.elapsed() < Duration::from_secs(10), "the sweep never ended");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(save_within(&path, &mailbox(5), Duration::ZERO).is_ok());
}

#[test]
fn handing_in_a_state_copies_the_mailbox_without_the_saver_waiting() {
    // Review of R6.3: the copy of what is handed in is made without the queue's lock, and a
    // state already on its way is neither copied nor queued twice.
    let tmp = Temp::new("submit-lock");
    let path = tmp.file();
    let saver = Saver::spawn(|| {}).unwrap();
    // The file is held here, so the first state taken waits to be written and the queue can be
    // looked at meanwhile.
    let held = shared(&path);
    let gate = lock(&held.state);
    let (one, two) = (mailbox(3), mailbox(6));
    saver.submit(&path, &one, 1);
    let t = Instant::now();
    while lock(&saver.queue.jobs).writing.is_none() {
        assert!(t.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(2));
    }
    // The state being written isn't queued again; a newer one waits its turn, and a newer one
    // still takes its place, once.
    saver.submit(&path, &one, 1);
    assert!(lock(&saver.queue.jobs).waiting.is_empty(), "the state being written was queued again");
    saver.submit(&path, &one, 2);
    saver.submit(&path, &two, 3);
    saver.submit(&path, &two, 3);
    {
        let jobs = lock(&saver.queue.jobs);
        assert_eq!(jobs.waiting.iter().map(|j| j.rev).collect::<Vec<_>>(), [3]);
        assert!(jobs.waiting.first().is_some_and(|j| j.mailbox == two));
    }
    drop(gate);
    saver.flush();
    let revs: Vec<u64> = saver.reports().iter().map(|r| r.rev).collect();
    assert_eq!(revs, [1, 3]);
    assert!(whole(&path) == two);
}

#[test]
fn a_save_that_fails_is_reported_leaves_the_file_and_works_when_tried_again() {
    let tmp = Temp::new("failure");
    let path = tmp.file();
    let old = mailbox(8);
    save(&path, &old).unwrap();
    let on_disk = fs::read(&path).unwrap();
    // The new state needs a content file that can't be written: something is in its place.
    let extra = noise(21, 20_000);
    let mut new = old.clone();
    let inbox = new.inbox().unwrap();
    new.add_message(Message {
        folder: inbox,
        attachments: vec![Attachment::new("x.bin", "application/octet-stream", extra.clone())],
        ..Default::default()
    })
    .unwrap();
    let blocked = blob_file(&path, &extra);
    fs::create_dir_all(blocked.join("in the way")).unwrap();

    let error = save(&path, &new).unwrap_err();
    assert!(error.contains("content file"), "{error}");
    assert_eq!(fs::read(&path).unwrap(), on_disk);
    assert!(whole(&path) == old);
    // Through the saver: the window hears why, and the file is as it was.
    let saver = Saver::spawn(|| {}).unwrap();
    saver.submit(&path, &new, 1);
    saver.flush();
    let reports = saver.reports();
    assert!(matches!(reports.as_slice(), [SaveReport { rev: 1, result: Err(e), .. }] if e.contains("content file")), "{reports:?}");
    assert_eq!(fs::read(&path).unwrap(), on_disk);
    // Handed in again once the trouble is over (the window does that), it goes through.
    fs::remove_dir_all(&blocked).unwrap();
    saver.submit(&path, &new, 1);
    saver.flush();
    assert_eq!(saver.reports(), [SaveReport { path: path.clone(), rev: 1, result: Ok(()) }]);
    assert!(whole(&path) == new);
    assert!(files(&tmp.0).iter().all(|(f, _)| f.extension().is_none_or(|e| e != "tmp")));

    // Nowhere to write at all: an error, and nothing appears.
    let nowhere = tmp.0.join("no such folder").join("mailbox.mailcraft");
    assert!(save(&nowhere, &new).is_err() && save_single(&nowhere, &new).is_err());
    assert!(!nowhere.parent().unwrap().exists());
}

/// The mailbox file of format 2 and its content files, as the program before format 3 wrote them:
/// the mailbox as JSON, each message's content outside named under `blobs`.
fn save_v2(path: &Path, mb: &Mailbox) {
    let dir = blob_dir(path);
    let mut hashes = HashMap::new();
    let (mut messages, mut blobs) = (serde_json::Map::new(), serde_json::Map::new());
    for (id, m) in &mb.messages {
        let p = prepare(*id, m, &mut hashes, None).unwrap();
        for (r, bytes) in p.parts.content(m) {
            let _ = make_dir(&dir);
            put(&dir, &r, bytes).unwrap();
        }
        messages.insert(id.to_string(), serde_json::from_slice(&p.json).unwrap());
        if !p.refs.is_empty() {
            blobs.insert(id.to_string(), serde_json::from_slice(&p.refs).unwrap());
        }
    }
    let mut file = serde_json::to_value(mb).unwrap();
    file["version"] = json!(2);
    file["messages"] = Value::Object(messages);
    file["blobs"] = Value::Object(blobs);
    fs::write(path, serde_json::to_vec(&file).unwrap()).unwrap();
}

#[test]
fn a_mailbox_isn_t_saved_where_its_content_isn_t() {
    let tmp = Temp::new("elsewhere");
    let path = tmp.file();
    let mb = mailbox(12);
    save(&path, &mb).unwrap();
    let opened = with_budget(1, || open(&path).unwrap());
    for (id, was) in &mb.messages {
        let whole_inside = body_outside(was) == 0 && was.attachments.iter().all(|a| a.size() <= INLINE_MAX);
        assert_eq!(opened.mailbox.message(*id).unwrap().is_loaded(), whole_inside, "message {id}");
    }
    assert!(opened.mailbox.messages.values().any(|m| !m.is_loaded()));
    let other = tmp.0.join("other.mailcraft");
    let err = save(&other, &opened.mailbox).unwrap_err();
    assert!(err.contains("opened from another mailbox"), "{err}");
    assert!(!other.exists() && !blob_dir(&other).exists());
    // Where it was opened it saves as it is.
    let mut edited = opened.mailbox.clone();
    let first = *edited.messages.keys().next().unwrap();
    edited.message_mut(first).unwrap().read = true;
    assert_eq!(save(&path, &edited).unwrap().blobs, 0);
}

#[test]
fn every_content_name_in_a_damaged_file_is_found_wherever_it_falls() {
    let names: Vec<Digest> = (0..4u8).map(|i| Digest::of(&[i])).collect();
    let mut bytes = noise(3, (1 << 20) - 30);
    for (i, d) in names.iter().enumerate() {
        bytes.extend_from_slice(format!("x\"{}\"{}", d.hex(), if i == 2 { "\u{0}\u{1}" } else { "" }).as_bytes());
    }
    // Not names: too short, upper case, not closed.
    bytes.extend_from_slice(format!("\"{}\" \"{}\" \"{}", &names[0].hex()[1..], names[1].hex().to_uppercase(), names[2].hex()).as_bytes());
    let mut found = HashSet::new();
    names_in(&bytes[..], &mut found, &mut HashSet::new()).unwrap();
    assert_eq!(found, names.iter().copied().collect::<HashSet<_>>());
}

/// `MAILCRAFT_BENCH_MESSAGES=50000 cargo test -p mailcraft-store --release -- --ignored
/// fifty_thousand_messages` (2 GB under the system's temporary folder while it runs).
#[test]
#[ignore = "builds 2 GB of mail; run by hand"]
fn fifty_thousand_messages_with_two_gigabytes_of_content_open_under_a_small_budget() {
    let messages: usize = std::env::var("MAILCRAFT_BENCH_MESSAGES").ok().and_then(|n| n.parse().ok()).unwrap_or(50_000);
    let body_len = (2u64 << 30) / messages as u64;
    let tmp = Temp::new("fifty-thousand");
    let path = tmp.file();
    let mut mb = Mailbox::with_local_account("Avery Quinn", "avery@example.org");
    let inbox = mb.inbox().unwrap();
    let t = Instant::now();
    for i in 0..messages {
        let mut text = format!("Message {i}.\n");
        let line = format!("Line of message {i} with words that differ: {:x}\n", (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        while (text.len() as u64) < body_len {
            text.push_str(&line);
        }
        let m = Message {
            folder: inbox,
            subject: format!("Message {i}"),
            from: Address::new("Ada Aldrin", "ada@example.org"),
            to: vec![Address::new("Avery Quinn", "avery@example.org")],
            date: 1_600_000_000 + i as i64 * 60,
            body: mailcraft_model::Body { text, html: None },
            ..Default::default()
        };
        mb.add_message(m).unwrap();
    }
    eprintln!("built {messages} messages of {body_len} bytes in {:?}", t.elapsed());
    let t = Instant::now();
    let saved = save(&path, &mb).unwrap();
    eprintln!("saved: {saved:?} in {:?}", t.elapsed());
    drop(mb);
    let rss = || fs::read_to_string("/proc/self/statm").ok().and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok()).map(|pages| pages * 4096);
    let before = rss();
    let t = Instant::now();
    let opened = with_budget(256 << 20, || open(&path).unwrap());
    let took = t.elapsed();
    let after = rss();
    let in_memory: u64 = opened.mailbox.messages.values().map(|m| m.body.text.len() as u64).sum();
    eprintln!(
        "opened {} messages in {took:?}: {} bodies in memory ({in_memory} bytes), {} on disk, {} missing; RSS {:?} -> {:?}",
        opened.mailbox.messages.len(),
        opened.loaded,
        opened.deferred,
        opened.unavailable,
        before,
        after
    );
    assert_eq!(opened.mailbox.messages.len(), messages);
    assert!(in_memory <= 256 << 20 && opened.loaded + opened.deferred == messages && opened.unavailable == 0);
    assert!(took < Duration::from_secs(120), "{took:?}");
    if let (Some(before), Some(after)) = (before, after) {
        assert!(after.saturating_sub(before) < 1 << 30, "memory grew by {} bytes", after.saturating_sub(before));
    }
    // The newest have their bodies; the oldest wait.
    let order = newest_first(&opened.mailbox);
    assert!(!opened.mailbox.message(order[0]).unwrap().body_is_kept() && opened.mailbox.message(*order.last().unwrap()).unwrap().body_is_kept());
}

/// Format 3: the log of records.
/// The content files beside the mailbox file at `path`.
fn content_files(path: &Path) -> usize {
    fs::read_dir(blob_dir(path)).into_iter().flatten().flatten().flat_map(|sub| fs::read_dir(sub.path()).into_iter().flatten().flatten()).count()
}

#[test]
fn content_let_go_of_goes_from_disk_once_a_state_that_new_is_saved_in_the_background() {
    // #143: mail outside its window went back to its headers and preview.
    let tmp = Temp::new("forget");
    let path = tmp.file();
    let mut mb = mailbox(3);
    let saver = Saver::spawn(|| {}).unwrap();
    saver.submit(&path, &mb, 1);
    saver.flush();
    let before = content_files(&path);
    assert!(before >= 4, "{before}");
    // Message 0's own text goes; the file it shares with another message stays for that one.
    let id = *mb.messages.keys().next().unwrap();
    let names = content_names(id, mb.messages.get(&id).unwrap());
    assert!(names.len() >= 2, "{names:?}");
    forget_when_saved(&path, 2, names.clone());
    // A save of an older state removes nothing.
    saver.submit(&path, &mb, 1);
    saver.flush();
    assert_eq!(content_files(&path), before);
    let m = mb.message_mut(id).unwrap();
    (m.body, m.attachments) = (mailcraft_model::Body { text: "The words of it.".into(), html: None }, Vec::new());
    saver.submit(&path, &mb, 2);
    saver.flush();
    let after = content_files(&path);
    assert!(after < before, "{after} of {before}");
    let shared_still = names.iter().filter(|r| mb.messages.values().any(|m| m.attachments.iter().any(|a| a.data.len() as u64 == r.len))).count();
    assert_eq!(before - after, names.len() - shared_still, "the shared file stays");
    assert!(whole(&path) == mb);
    assert!(lock(&shared(&path).forgetting).is_empty());
}

#[path = "store_index_tests.rs"]
mod format3;

#[path = "store_budget_tests.rs"]
mod budget;

/// The folders and files the app keeps beside the mailbox (pictures, logs, its settings) are its
/// owner's alone too: made so, and an open folder from an earlier version closed.
#[cfg(unix)]
#[test]
fn private_folders_and_files_for_the_app() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let temp = Temp::new("private-helpers");
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let deep = temp.0.join("settings").join("logs");
    create_private_dir_all(&deep).unwrap();
    assert_eq!((mode(&temp.0.join("settings")), mode(&deep)), (0o700, 0o700));
    // Already there: no error.
    create_private_dir_all(&deep).unwrap();

    // A file left over is replaced by one of the owner's, not written through.
    let file = deep.join("index.part");
    fs::write(&file, "left over").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    create_private_replacing(&file).unwrap().write_all(b"new").unwrap();
    assert_eq!((mode(&file), fs::read(&file).unwrap()), (0o600, b"new".to_vec()));
    let elsewhere = temp.0.join("elsewhere");
    fs::write(&elsewhere, "untouched").unwrap();
    let link = deep.join("linked.part");
    symlink(&elsewhere, &link).unwrap();
    create_private_replacing(&link).unwrap();
    assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "untouched");

    // An open folder is closed; nothing there is no error; a link or a file is not a folder.
    let open = temp.0.join("open");
    fs::create_dir(&open).unwrap();
    fs::set_permissions(&open, fs::Permissions::from_mode(0o755)).unwrap();
    make_private(&open).unwrap();
    assert_eq!(mode(&open), 0o700);
    make_private(&temp.0.join("missing")).unwrap();
    let shared = temp.0.join("shared");
    fs::create_dir(&shared).unwrap();
    fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).unwrap();
    let to_shared = temp.0.join("to-shared");
    symlink(&shared, &to_shared).unwrap();
    assert!(make_private(&to_shared).is_err());
    assert_eq!(mode(&shared), 0o755);
}

#[test]
fn a_json_file_of_empty_messages_is_refused_while_it_is_read() {
    let t = Temp::new("empty-messages");
    let mut json = String::from("{\"messages\":{");
    for i in 1..=600_000 {
        if i > 1 {
            json.push(',');
        }
        json.push_str(&format!("\"{i}\":{{}}"));
    }
    json.push_str("}}");
    fs::write(t.file(), json).unwrap();
    // (A small budget still reads 250,000 items; 600,000 are more. Room enough for what parsing
    // 250,000 builds, so that it is the count that refuses them.)
    let room = crate::test_support::Limits { element_bytes: 1 << 30, stream: false };
    let err = crate::test_support::with_limits(room, || with_budget(64 << 20, || open(&t.file()))).err().unwrap();
    assert!(err.contains("more items"), "{err}");
    // A reasonable file opens under the same budget.
    fs::write(t.file(), "{\"messages\":{\"1\":{},\"2\":{}}}").unwrap();
    assert!(with_budget(64 << 20, || open(&t.file())).is_ok());
}

#[path = "store_headers_tests.rs"]
mod headers;

#[path = "store_pack_tests.rs"]
mod pack_tests;

#[path = "store_sealed_tests.rs"]
mod sealed;

#[path = "store_again_tests.rs"]
mod again;
#[path = "store_place_tests.rs"]
mod place_tests;

#[path = "store_whole_again_tests.rs"]
mod whole_again;

#[path = "store_send_state_tests.rs"]
mod send_state;

/// #815: content written ahead stays protected through a save taken before it was asked for again
/// (a batch taken in since), and is let go of by the first save from a state after that.
#[test]
fn protection_of_content_written_ahead_ends_only_with_a_later_save() {
    let tmp = Temp::new("ahead-seq");
    let path = tmp.file();
    let mut mb = mailbox(1);
    let inbox = mb.inbox().unwrap();
    let bytes = noise(77, 5_000);
    let file = Attachment::new("a.bin", "application/octet-stream", bytes.clone());
    mb.add_message(Message { folder: inbox, subject: "Has it".into(), attachments: vec![file], ..Default::default() }).unwrap();
    let digest = Digest::of(&bytes);
    let still = |path: &Path| lock(&shared(path).ahead).contains_key(&digest);
    // Asked for again after the state was taken: the save that names it doesn't end the protection.
    let seq = next_seq();
    protect(&path, &digest);
    save_as_of(&path, &mb, seq).unwrap();
    assert!(still(&path));
    // A save from a state taken after does.
    save(&path, &mb).unwrap();
    assert!(!still(&path));
}

#[cfg(unix)]
#[test]
fn a_content_folder_that_is_a_link_is_never_written_through_or_emptied() {
    let tmp = Temp::new("link");
    let path = tmp.file();
    let elsewhere = tmp.0.join("somebody-elses");
    let sub = elsewhere.join("ab");
    fs::create_dir_all(&sub).unwrap();
    let name = "ab".to_string() + &"0".repeat(62);
    let theirs = sub.join(&name);
    fs::write(&theirs, b"theirs").unwrap();
    std::os::unix::fs::symlink(&elsewhere, blob_dir(&path)).unwrap();
    // (No mailbox file: the case `remove_unwritten` is for.)
    assert_eq!(remove_unwritten(&path), 0);
    assert!(theirs.exists());
    let bytes = noise(5, 3000);
    assert!(stash(&path, &Digest::of(&bytes), &bytes).is_err());
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 1);
}

#[test]
fn content_a_virus_scanner_takes_away_is_told_apart_from_a_failed_write() {
    let t = Temp::new("scanner");
    let dir = blob_dir(&t.file());
    let r = Ref { hash: Digest::of(b"a part a scanner dislikes"), len: 25 };
    let gone = std::io::Error::from(std::io::ErrorKind::NotFound);
    // The folder went too: that is no scanner, and the save fails.
    assert!(!refused_by_scanner(&dir, &r, &gone));
    // The file went and its folder stayed: a scanner took it.
    let (sub, _) = blob_path(&dir, &r.hash).unwrap();
    fs::create_dir_all(&sub).unwrap();
    assert!(refused_by_scanner(&dir, &r, &gone));
    // "Access denied" for this one file while another can be made beside it: a scanner (Windows;
    // elsewhere a refusal is the folder's own, and fails the save).
    let denied = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    assert_eq!(refused_by_scanner(&dir, &r, &denied), cfg!(windows));
    assert!(fs::read_dir(&sub).unwrap().next().is_none(), "the file tried beside it is gone");
    // A folder in the file's place is no scanner, whatever Windows calls it.
    let (_, file) = blob_path(&dir, &r.hash).unwrap();
    fs::create_dir(&file).unwrap();
    assert!(!refused_by_scanner(&dir, &r, &denied));
    fs::remove_dir(&file).unwrap();
    fs::remove_dir(&sub).unwrap();
    // A full disk, or anything else, still fails the save.
    assert!(!refused_by_scanner(&dir, &r, &std::io::Error::other("no space left")));
    assert!(!refused_by_scanner(&dir, &r, &std::io::Error::from(std::io::ErrorKind::PermissionDenied)));
    // Windows says it in so many words.
    assert_eq!(refused_by_scanner(&t.0, &r, &std::io::Error::from_raw_os_error(225)), cfg!(windows));
}

/// #1311: a virus scanner holding a content file's name for a moment (Bitdefender) doesn't fail
/// the save: the write is tried again until it lets go.
#[cfg(windows)]
#[test]
fn content_a_scanner_holds_for_a_moment_is_written_when_it_lets_go() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let t = Temp::new("scanner-holds");
    let dir = blob_dir(&t.file());
    let bytes = b"a part a scanner looks at a while";
    let r = Ref { hash: Digest::of(bytes), len: bytes.len() as u64 };
    let (sub, file) = blob_path(&dir, &r.hash).unwrap();
    fs::create_dir_all(&sub).unwrap();
    // Something at the name, held with no sharing at all, as a scanner may hold it.
    fs::write(&file, b"x").unwrap();
    let held = fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
    let scanner = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        drop(held);
    });
    assert!(put(&dir, &r, bytes).unwrap());
    scanner.join().unwrap();
    assert_eq!(fs::read(&file).unwrap(), bytes);
}

/// #1311: a file a scanner never lets go of (Bitdefender refusing what it flags, "access
/// denied" at every save) is told apart from a folder that can't be written to: that one part is
/// left out and the rest of the mailbox saved.
#[cfg(windows)]
#[test]
fn content_a_scanner_never_lets_go_of_is_left_out() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let t = Temp::new("scanner-keeps");
    let dir = blob_dir(&t.file());
    let bytes = b"a part a scanner refuses for good";
    let r = Ref { hash: Digest::of(bytes), len: bytes.len() as u64 };
    let (sub, file) = blob_path(&dir, &r.hash).unwrap();
    fs::create_dir_all(&sub).unwrap();
    fs::write(&file, b"x").unwrap();
    let _held = fs::OpenOptions::new().read(true).share_mode(0).open(&file).unwrap();
    let e = put(&dir, &r, bytes).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::PermissionDenied);
    assert!(refused_by_scanner(&dir, &r, &e));
}

/// #1311: a part whose file a save left out (a virus scanner refused or took it away) is not
/// let go of from memory, where it is then the only copy.
#[test]
fn a_part_whose_file_is_missing_is_never_let_go_of() {
    let mut mb = mailbox(24);
    let id = first_with(&mb, |m| m.body.text.len() > INLINE_MAX);
    if let Some(m) = mb.messages.get_mut(&id) {
        Arc::make_mut(m).attachments.clear();
    }
    let t = Temp::new("missing-part");
    let path = t.file();
    save(&path, &mb).unwrap();
    let m = mb.message(id).unwrap();
    assert!(evictable(&KeptNow::of(&path).unwrap(), id, m).is_some(), "safely on disk, it can go");
    fs::remove_file(blob_file(&path, m.body.text.as_bytes())).unwrap();
    let kept = evictable(&KeptNow::of(&path).unwrap(), id, m);
    assert!(kept.is_none_or(|lean| lean.body.text == m.body.text), "the only copy stays in memory");
}

/// A content folder reached through a link may be another mailbox's: what this mailbox no longer
/// names is no reason to take anything of that one's, by a sweep or once a save lets it go.
#[test]
fn a_sweep_never_empties_another_mailboxs_content_through_a_link() {
    let tmp = Temp::new("linked-root");
    let (ours, theirs) = (tmp.0.join("ours.mailcraft"), tmp.0.join("theirs.mailcraft"));
    let mb = mailbox(3);
    save(&theirs, &mb).unwrap();
    let their_dir = blob_dir(&theirs);
    let before = files(&their_dir);
    assert!(before.len() >= 4, "{before:?}");
    // Old enough for any sweep.
    for (file, _) in &before {
        age(file, Duration::from_secs(3600));
    }
    // A mailbox that names nothing, whose content folder is a link to theirs.
    save(&ours, &Mailbox::default()).unwrap();
    let _ = fs::remove_dir_all(blob_dir(&ours));
    if !link(&their_dir, &blob_dir(&ours)) {
        eprintln!("links can't be made here");
        return;
    }
    assert_eq!(sweep(&ours, Duration::ZERO).unwrap().removed, 0);
    // What their messages name, let go of by ours.
    let id = *mb.messages.keys().next().unwrap();
    forget_when_saved(&ours, 1, content_names(id, mb.messages.get(&id).unwrap()));
    save(&ours, &Mailbox::default()).unwrap();
    assert_eq!(forget_due(&ours, 1).removed, 0);
    assert_eq!(files(&their_dir), before);
    assert!(whole(&theirs) == mb);
}

/// A two-digit folder of a mailbox's own content folder that is a link leads elsewhere: content let
/// go of is never removed through it.
#[test]
fn content_let_go_of_is_never_removed_through_a_linked_folder() {
    let tmp = Temp::new("linked-sub");
    let path = tmp.file();
    let mut mb = mailbox(3);
    save(&path, &mb).unwrap();
    let id = *mb.messages.keys().next().unwrap();
    let names = content_names(id, mb.messages.get(&id).unwrap());
    // Each folder its content is in is put elsewhere, a link left in its place.
    let elsewhere = tmp.0.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let dir = blob_dir(&path);
    let mut moved = Vec::new();
    for r in &names {
        let (sub, _) = blob_path(&dir, &Digest(r.sha256)).unwrap();
        if !fs::symlink_metadata(&sub).is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let to = elsewhere.join(sub.file_name().unwrap());
        fs::rename(&sub, &to).unwrap();
        if !link(&to, &sub) {
            eprintln!("links can't be made here");
            return;
        }
        moved.push(sub);
    }
    assert!(!moved.is_empty());
    let before = files(&elsewhere);
    assert!(!before.is_empty());
    forget_when_saved(&path, 2, names);
    let m = mb.message_mut(id).unwrap();
    (m.body, m.attachments) = (mailcraft_model::Body { text: "The words of it.".into(), html: None }, Vec::new());
    save(&path, &mb).unwrap();
    // (A save writing into one makes it a folder of its own again; the rest stay links.)
    forget_due(&path, 2);
    assert_eq!(files(&elsewhere), before);
}

#[test]
fn only_folders_of_its_own_lead_to_content() {
    let tmp = Temp::new("own-folders");
    let dir = tmp.0.join("x.blobs");
    let sub = dir.join("ab");
    fs::create_dir_all(&sub).unwrap();
    let file = sub.join("ab00");
    for file in [&file, &dir.join("headers-1.pack"), &tmp.0.join("ab00"), &dir.join("ab00")] {
        fs::write(file, "x").unwrap();
    }
    let in_own_folders = |dir: &Path, file: &Path| matches!(kind_within(dir, file), Ok(Some(kind)) if kind.is_file());
    assert!(in_own_folders(&dir, &file));
    assert!(in_own_folders(&dir, &dir.join("headers-1.pack")));
    // Not below it, or nothing below it at all, or a step back up.
    assert!(!in_own_folders(&dir, &tmp.0.join("ab00")));
    assert!(!in_own_folders(&dir, &dir));
    assert!(!in_own_folders(&dir, &sub.join("..").join("ab00")));
    // A folder that isn't there.
    assert!(!in_own_folders(&dir, &dir.join("cd").join("cd00")));
    let elsewhere = tmp.0.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::write(elsewhere.join("cd00"), "x").unwrap();
    if link(&elsewhere, &dir.join("cd")) {
        assert!(!in_own_folders(&dir, &dir.join("cd").join("cd00")));
        let linked = tmp.0.join("linked.blobs");
        assert!(link(&dir, &linked));
        assert!(!in_own_folders(&linked, &linked.join("ab").join("ab00")));
    }
}
