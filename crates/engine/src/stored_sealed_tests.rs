// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A session on an encrypted mailbox, and on one whose encryption was being changed: the files
//! beside it (documents of a calendar server, the word index) are told of, or are in it, and
//! nothing is in the clear.

use super::*;
use crate::store::convert::{self, Agreed, ConvertProgress, Lost, STOP_AT, STOPPED};
use crate::store::seal::{self, MailboxId, MailboxKey, MailboxKeys};

#[path = "stored_linked_files_tests.rs"]
mod linked_files;

#[cfg(unix)]
#[path = "store_names_tests.rs"]
mod names;

#[test]
fn an_encrypted_mailbox_is_the_same_mailbox_with_nothing_of_it_in_the_clear() {
    let mut mb = secret_mailbox(12);
    let t = Temp::new("sealed-whole");
    let path = t.file();
    save(&path, &mb).unwrap();
    // What else MailCraft keeps beside it: documents of a calendar server, the word index, and
    // copies of earlier files.
    let mut docs = crate::dav_raw::Store::open(&path, 7);
    assert!(docs.keep("/cal/one.ics", "\"1\"", SECRETS[6], 0, &HashMap::new));
    drop(docs);
    let mut words = crate::words::Words::open(&path, mb.messages.values().cloned().collect());
    words.wait();
    assert!(words_file(&path).exists());
    for aside in
        ["mailbox.mailcraft.format1", "mailbox.mailcraft.damaged-17", "mailbox.mailcraft.before-0.9.0", "mailbox (backup 2026-10-16).mailcraft"]
    {
        fs::copy(&path, t.0.join(aside)).unwrap();
    }
    fs::write(t.0.join("mailbox.mailcraft.1-ab-2.tmp"), SECRETS[2]).unwrap();
    assert_eq!(convert::plain_copies(&path).len(), 4);

    let sealed = Sealed::new();
    let done = sealed.encrypt(&path);
    assert_eq!((done.missing, done.left), (0, Vec::new()));
    assert!(done.pieces > 12);
    assert_nothing_in_the_clear(&t.0, &mb);
    assert!(!convert::unfinished(&path) && !beside(&path, PLAIN).exists() && !words_file(&path).exists());
    assert_is(&path, &mb);
    assert_eq!(crate::dav_raw::read(&path, 7, "/cal/one.ics", "\"1\"").as_deref(), Some(SECRETS[6]));
    assert!(crate::dav_raw::has(&path, 7, "/cal/one.ics", "\"1\"") && !crate::dav_raw::has(&path, 7, "/cal/one.ics", "\"2\""));

    // Saves appended, the whole rewrite, a sweep, more documents, the words again.
    for n in 0..8 {
        read_one(&mut mb, n);
        let saved = save(&path, &mb).unwrap();
        assert!(!saved.compacted || n == 0, "{n}: {saved:?}");
    }
    let mut m = Message::clone(mb.messages.values().next().unwrap());
    (m.id, m.body.text) = (0, format!("{} late", SECRETS[2]).repeat(500));
    mb.add_message(m).unwrap();
    save(&path, &mb).unwrap();
    let mut docs = crate::dav_raw::Store::open(&path, 7);
    assert!(docs.has_one("/cal/one.ics"));
    assert!(docs.keep("/cal/two.ics", "\"2\"", SECRETS[6], 0, &HashMap::new));
    drop(docs);
    crate::dav_raw::settle();
    drop(words);
    let mut words = crate::words::Words::open(&path, mb.messages.values().cloned().collect());
    words.wait();
    assert!(words.complete() || words.lock().is_some());
    sweep(&path, Duration::ZERO).unwrap();
    assert_nothing_in_the_clear(&t.0, &mb);
    assert!(!words_file(&path).exists());
    assert_is(&path, &mb);

    // A new start: nothing without the key, everything with it.
    drop(words);
    sealed.restart(&path);
    assert!(is_locked(&path) && sealed_id(&path).unwrap() == Some(sealed.id));
    unlock_with(&path, &sealed).unwrap();
    assert_is(&path, &mb);

    // And in the clear again.
    let done = convert::decrypt(&path, &Lost::default(), &ConvertProgress::default()).unwrap();
    assert_eq!((done.missing, done.left), (0, Vec::new()));
    assert!(!beside(&path, seal::FOLDER).exists() && !beside(&path, SEALED_DAV).exists());
    assert!(fs::read(&path).unwrap().starts_with(crate::io::INDEX_MAGIC));
    assert_is(&path, &mb);
    assert_eq!(crate::dav_raw::read(&path, 7, "/cal/two.ics", "\"2\"").as_deref(), Some(SECRETS[6]));
    read_one(&mut mb, 1);
    save(&path, &mb).unwrap();
    assert_is(&path, &mb);
}

/// Everything that writes, asked to write a mailbox it has no key for.
#[test]
fn without_the_key_nothing_is_opened_written_swept_or_begun_anew() {
    let mb = secret_mailbox(8);
    let t = Temp::new("sealed-locked");
    let path = t.file();
    save(&path, &mb).unwrap();
    let sealed = Sealed::new();
    sealed.encrypt(&path);
    // Something for a sweep, and an interrupted change, to be tempted by.
    fs::create_dir_all(beside(&path, seal::FOLDER).join("ab")).unwrap();
    fs::write(beside(&path, seal::FOLDER).join("ab").join("ab".repeat(32)), b"orphan").unwrap();
    fs::write(beside(&path, convert::CONVERTING), b"plain\n").unwrap();
    sealed.restart(&path);
    let before = snapshot(&t.0);
    let fresh = Mailbox::with_local_account("Nobody", "nobody@example.org");
    let locked = |e: String| assert!(e.contains("encrypted"), "{e}");
    let all = |fresh: &Mailbox| {
        locked(open(&path).unwrap_err());
        locked(open_for_window(&path, &OpenProgress::default()).unwrap_err());
        locked(open_ahead(&path, &OpenProgress::default()).unwrap_err());
        locked(save(&path, fresh).unwrap_err());
        locked(save_within(&path, fresh, Duration::from_millis(50)).unwrap_err());
        locked(save_single(&path, fresh).unwrap_err());
        locked(stash(&path, &Digest::of(b"x"), b"x").unwrap_err());
        locked(copy_content(&path, &t.0.join("other.mailcraft"), &mb).unwrap_err());
        locked(save_copy(&path, &t.0.join("other.mailcraft"), fresh).unwrap_err());
        locked(keep_sealed(&path, &t.0.join("other.mailcraft")).unwrap_err());
        locked(sweep(&path, Duration::ZERO).unwrap_err());
        locked(convert::decrypt(&path, &Lost::default(), &ConvertProgress::default()).unwrap_err().to_string());
        locked(
            convert::encrypt(&path, MailboxId::random().unwrap(), &MailboxKey::random().unwrap(), &Agreed::default(), &ConvertProgress::default())
                .unwrap_err()
                .to_string(),
        );
        forget_when_saved(&path, 1, content_names(1, mb.messages.values().next().unwrap()));
        assert_eq!(forget_due(&path, 1), Swept::default());
        assert_eq!(remove_unwritten(&path), 0);
        convert::look_beside(&path);
        assert!(convert::remove_left(&path).is_err() && convert::set_aside(&path).is_err());
        let mut docs = crate::dav_raw::Store::open(&path, 7);
        docs.keep("/cal/one.ics", "\"1\"", "x", 0, &HashMap::new);
        drop(docs);
        crate::dav_raw::sweep(&path, 7, &HashSet::new());
        crate::dav_raw::settle();
        let mut words = crate::words::Words::open(&path, mb.messages.values().cloned().collect());
        words.wait();
        drop(words);
        let saver = Saver::spawn(|| {}).unwrap();
        saver.submit(&path, fresh, 9);
        saver.sweep_later(&path);
        saver.flush();
        assert!(saver.reports().iter().all(|r| r.result.is_err()));
        drop(saver);
        assert_eq!(snapshot(&t.0), before);
    };
    all(&fresh);
    // A wrong key opens nothing and changes nothing either.
    assert_eq!(unlock(&path, &MailboxKey::random().unwrap()).unwrap_err(), seal::WRONG_KEY);
    all(&fresh);
    struct Refusing;
    impl MailboxKeys for Refusing {
        fn key(&self, _: &MailboxId) -> Result<Option<MailboxKey>, String> {
            Err("the credential store is locked".into())
        }
    }
    locked(unlock_with(&path, &Refusing).unwrap_err());
    // Through a session, as File › Open, File › Save As over it, and a new mailbox saved there.
    let mut s = Session::new(fresh.clone());
    let file = json!({"path": path.to_string_lossy()});
    assert!(s.run("file.open", &file).is_err());
    assert!(s.path.is_none(), "a mailbox that didn't open is no place to save to");
    assert!(s.run("file.save", &file).is_err() && s.run("file.saveAs", &file).is_err());
    assert_eq!(snapshot(&t.0), before);
    // And with the key it is all there still.
    unlock_with(&path, &sealed).unwrap();
    assert_is(&path, &mb);
}

#[test]
fn a_change_cut_short_is_told_when_the_mailbox_is_opened_from_the_file_menu() {
    let t = Temp::new("sealed-file-open");
    let path = t.file();
    let mb = secret_mailbox(4);
    save(&path, &mb).unwrap();
    let sealed = Sealed::new();
    STOP_AT.set(7);
    assert!(convert::encrypt(&path, sealed.id, &sealed.key, &Agreed::default(), &ConvertProgress::default()).is_err());
    STOP_AT.set(0);
    assert!(convert::unfinished(&path) && beside(&path, PLAIN).exists());
    let mut s = Session::new(Mailbox::with_local_account("Nobody", "nobody@example.org"));
    s.run("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    let said = s.run("file.encryption", &json!({})).unwrap();
    let left = said["left"].as_array().unwrap();
    assert!(left.contains(&json!(beside(&path, PLAIN).to_string_lossy())), "{said}");
    // (What is noted is on a thread of its own, which has the mailbox's state meanwhile.)
    assert_eq!(convert::remove_left(&path).unwrap(), Vec::<PathBuf>::new());
    assert!(!convert::unfinished(&path) && !beside(&path, PLAIN).exists());
    assert_nothing_in_the_clear(&t.0, &mb);
}

#[test]
fn an_encrypted_mailbox_is_not_saved_over_a_file_in_the_clear() {
    let t = Temp::new("sealed-over-plain");
    let path = t.file();
    let mb = secret_mailbox(4);
    save(&path, &mb).unwrap();
    Sealed::new().encrypt(&path);
    let other = t.0.join("other.mailcraft");
    save(&other, &Mailbox::with_local_account("Nobody", "nobody@example.org")).unwrap();
    let before = snapshot(&t.0);
    let mut s = Session::new(open(&path).unwrap().mailbox);
    s.path = Some(path.clone());
    assert!(s.run("file.save", &json!({"path": other.to_string_lossy()})).is_err());
    assert_eq!(s.path.as_deref(), Some(path.as_path()), "it is kept where it was");
    assert!(save_copy(&path, &other, &mb).is_err());
    assert_eq!(snapshot(&t.0), before);
    assert_nothing_in_the_clear(&t.0, &mb);
}

#[test]
fn a_mailbox_kept_elsewhere_or_copied_stays_encrypted() {
    let t = Temp::new("sealed-elsewhere");
    let path = t.file();
    let mb = secret_mailbox(5);
    save(&path, &mb).unwrap();
    let sealed = Sealed::new();
    sealed.encrypt(&path);
    let copy = t.0.join("copy.mailcraft");
    save_copy(&path, &copy, &mb).unwrap();
    assert_eq!(sealed_id(&copy).unwrap(), Some(sealed.id));
    let mut s = Session::new(open(&path).unwrap().mailbox);
    s.path = Some(path.clone());
    let moved = t.0.join("moved.mailcraft");
    s.run("file.save", &json!({"path": moved.to_string_lossy()})).unwrap();
    assert_eq!(sealed_id(&moved).unwrap(), Some(sealed.id));
    assert_nothing_in_the_clear(&t.0, &mb);
    assert_is(&copy, &mb);
    assert_is(&moved, &mb);
    // One file to carry somewhere is in the clear: its owner asked for just that.
    let one = t.0.join("one.mailcraft");
    s.run("file.saveAs", &json!({"path": one.to_string_lossy()})).unwrap();
    assert_eq!(sealed_id(&one).unwrap(), None);
    assert_is(&one, &mb);
}

/// What the mailbox keeps only on disk is in the copy made before a switch to Graph too.
#[test]
fn a_copy_of_an_encrypted_mailbox_holds_what_is_only_on_disk() {
    let t = Temp::new("sealed-copy-unloaded");
    let path = t.file();
    let mb = secret_mailbox(5);
    save(&path, &mb).unwrap();
    let sealed = Sealed::new();
    sealed.encrypt(&path);
    clear_cache();
    let unloaded = with_budget(1, || open(&path).unwrap()).mailbox;
    assert!(unloaded.messages.values().any(|m| !m.is_loaded()));
    let copy = t.0.join("mailbox (backup 2026-12-25).mailcraft");
    save_copy(&path, &copy, &unloaded).unwrap();
    fs::remove_dir_all(blob_dir(&path)).unwrap();
    clear_cache();
    assert_is(&copy, &mb);
}

/// As of one in the clear: a copy that would lack a part of a message isn't made, and nothing switches.
#[test]
fn an_encrypted_mailbox_does_not_switch_to_graph_when_its_backup_would_miss_something() {
    let mut mb = secret_mailbox(5);
    let account = mb.accounts[0].id;
    let a = mb.account_mut(account).unwrap();
    (a.kind, a.oauth) = (mailcraft_model::AccountKind::Imap, Some(mailcraft_model::OAuth::default()));
    let m = mb.messages.values().find(|m| m.body.text.len() > INLINE_MAX).unwrap().clone();
    let file = &m.attachments.last().unwrap().data;
    for (n, bytes) in [m.body.text.as_bytes(), file.as_slice()].into_iter().enumerate() {
        let t = Temp::new(&format!("sealed-backup-missing-{n}"));
        let path = t.file();
        save(&path, &mb).unwrap();
        Sealed::new().encrypt(&path);
        clear_cache();
        let mut s = Session::new(with_budget(1, || open(&path).unwrap()).mailbox);
        s.path = Some(path.clone());
        let before = s.mailbox.clone();
        // (Shown a moment ago, it is still in memory: the copy is made of the files.)
        fetch(&path, &content_ref(bytes)).unwrap();
        let (blob, aside) = (blob_file(&path, bytes), t.0.join("aside"));
        fs::rename(&blob, &aside).unwrap();
        let backups = || fs::read_dir(&t.0).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("(backup ")).count();
        let e = s.run("account.graphSwitch", &json!({"answer": "switchWithout"})).unwrap_err().to_string();
        assert!(e.contains("so nothing was changed") && e.contains(&format!("\"{}\"", m.subject)), "{e}");
        assert!(s.mailbox == before);
        assert_eq!(backups(), 0);
        // One that waits to be downloaded again is no reason not to switch.
        let (target, mut copy) = crate::cmd::graph_switch::prepare_backup(&s, account).unwrap();
        copy.message_mut(m.id).unwrap().unfetched = true;
        save_copy(&path, &target, &copy).unwrap();
        // There again, the switch goes on; a copy written over the earlier one is whole too.
        fs::rename(&aside, &blob).unwrap();
        let (_, copy) = crate::cmd::graph_switch::prepare_backup(&s, account).unwrap();
        save_copy(&path, &target, &copy).unwrap();
        assert_is(&target, &mb);
        let r = s.run("account.graphSwitch", &json!({"answer": "switchWithout"})).unwrap();
        assert_is(Path::new(r["backup"].as_str().unwrap()), &mb);
    }
}

/// An encrypted mailbox with a body gone gets no copy before a switch to Graph (#3336
/// review), nor anything left of one.
#[test]
fn a_missing_body_is_a_reason_to_have_no_copy() {
    let t = Temp::new("tidy-backup");
    let path = t.file();
    let mb = secret_mailbox(4);
    save(&path, &mb).unwrap();
    let sealed = Sealed::new();
    sealed.encrypt(&path);
    let html = mb.messages.values().next().unwrap().body.html.as_ref().unwrap();
    fs::remove_file(blob_file(&path, html.as_bytes())).unwrap();
    clear_cache();
    let opened = open_for_window(&path, &OpenProgress::default()).unwrap();
    let copy = t.0.join("mailbox (backup 2026-10-16).mailcraft");
    assert_eq!(opened.unavailable, 1);
    assert!(save_copy(&path, &copy, &opened.mailbox).unwrap_err().contains("can't be read"));
    assert!(!copy.exists() && !has_folder_beside(&copy));
}

/// The mailbox's lock as another program has it.
fn held_elsewhere(path: &Path) -> fs::File {
    let file = fs::OpenOptions::new().create(true).truncate(false).write(true).open(crate::mailbox_lock::lock_path(path)).unwrap();
    file.try_lock().unwrap();
    file
}

/// A second program that opens the mailbox while it is converted must not take what is being
/// written for what an earlier conversion left.
#[test]
fn nothing_is_tidied_up_or_converted_while_another_program_holds_the_mailbox() {
    for (on, step) in [(true, 5), (false, 5), (true, 7), (false, 7)] {
        let t = Temp::new(&format!("sealed-held-{on}-{step}"));
        let path = t.file();
        let mb = secret_mailbox(6);
        save(&path, &mb).unwrap();
        let sealed = Sealed::new();
        if !on {
            sealed.encrypt(&path);
        }
        // As far as the other program has got.
        STOP_AT.set(step);
        let progress = ConvertProgress::default();
        let stopped = if on {
            convert::encrypt(&path, sealed.id, &sealed.key, &Agreed::default(), &progress)
        } else {
            convert::decrypt(&path, &Lost::default(), &progress)
        };
        STOP_AT.set(0);
        assert_eq!(stopped.unwrap_err().to_string(), STOPPED);
        let other = held_elsewhere(&path);
        let before = snapshot(&t.0);
        let mut s = Session::new(Mailbox::with_local_account("Nobody", "nobody@example.org"));
        s.run("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
        open_for_window(&path, &OpenProgress::default()).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(snapshot(&t.0), before, "{on} {step}");
        let is_sealed = sealed_id(&path).unwrap().is_some();
        let again = if is_sealed {
            convert::decrypt(&path, &Lost::default(), &progress)
        } else {
            convert::encrypt(&path, sealed.id, &sealed.key, &Agreed::default(), &progress)
        };
        assert_eq!(again.unwrap_err().to_string(), convert::ELSEWHERE, "{on} {step}");
        assert_eq!(snapshot(&t.0), before, "{on} {step}");
        // Let go of, its owner can see to it.
        assert_eq!(convert::remove_left(&path).unwrap_err(), convert::ELSEWHERE);
        assert_eq!(convert::set_aside(&path).unwrap_err(), convert::ELSEWHERE);
        drop(other);
        open_for_window(&path, &OpenProgress::default()).unwrap();
        convert::remove_left(&path).unwrap();
        assert!(!convert::unfinished(&path), "{on} {step}");
        assert_is(&path, &mb);
    }
}

/// A file in the clear where an encrypted mailbox was is a question for its owner, and so is no file.
#[test]
fn a_file_in_the_clear_is_not_opened_in_an_encrypted_mailboxs_place() {
    let t = Temp::new("tidy-plain-here");
    let path = t.file();
    let mb = secret_mailbox(4);
    save(&path, &mb).unwrap();
    let old = fs::read(&path).unwrap();
    assert!(!convert::in_sealed_place(&path));
    let sealed = Sealed::new();
    sealed.encrypt(&path);
    assert!(!convert::in_sealed_place(&path));
    fs::remove_file(&path).unwrap();
    assert!(convert::in_sealed_place(&path), "no first start either");
    fs::write(&path, &old).unwrap();
    sealed.restart(&path);
    let before = snapshot(&t.0);
    assert_eq!(open(&path).unwrap_err(), convert::PLAIN_HERE);
    let mut s = Session::new(Mailbox::with_local_account("Nobody", "nobody@example.org"));
    let why = s.run("file.open", &json!({"path": path.to_string_lossy()})).unwrap_err().to_string();
    assert!(why.contains(convert::PLAIN_HERE), "{why}");
    assert_eq!(snapshot(&t.0), before);
    convert::accept_plain(&path);
    assert!(open(&path).is_ok() && !convert::in_sealed_place(&path));
}

/// What couldn't be removed is told after a crash as it is after a conversion that ended.
#[test]
fn what_a_tidying_after_a_crash_could_not_remove_is_told() {
    let t = Temp::new("tidy-told");
    let path = t.file();
    save(&path, &secret_mailbox(4)).unwrap();
    let copy = t.0.join("mailbox.mailcraft.format1");
    fs::copy(&path, &copy).unwrap();
    let sealed = Sealed::new();
    stopped_at(7, || turn_on(&sealed, &path));
    UNREMOVABLE.set(true);
    assert!(!convert::remove_left(&path).unwrap().is_empty());
    UNREMOVABLE.set(false);
    let told = convert::in_the_clear(&path);
    assert!(told.contains(&copy) && told.contains(&beside(&path, PLAIN)), "{told:?}");
    let mut s = Session::new(open(&path).unwrap().mailbox);
    s.path = Some(path.clone());
    let said = s.run("file.encryption", &json!({})).unwrap();
    assert_eq!(said["inTheClear"].as_array().map(Vec::len), Some(told.len()), "{said}");
    assert_eq!(convert::remove_left(&path).unwrap(), Vec::<PathBuf>::new());
    assert!(convert::in_the_clear(&path).is_empty() && !convert::unfinished(&path));
}
