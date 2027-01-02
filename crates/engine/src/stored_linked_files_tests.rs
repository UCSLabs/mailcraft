// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A session on a mailbox whose file, folder or what is beside it became a link, or was exchanged for
//! another's: whatever it does, nothing is written there, and it keeps the mailbox elsewhere whole. (The
//! storage by itself: `crates/store/src/store_linked_files_tests.rs`.)

use std::sync::Mutex;

use super::*;

/// The mailbox of a session as the window has it, open from `path`.
fn session_at(path: &Path) -> Session {
    let mut s = Session::new(open(path).unwrap().mailbox);
    s.path = Some(path.to_path_buf());
    s
}

/// [`crate::store::helpers::exchanged`], with the mailbox open in a session.
fn exchanged(t: &Temp, how: Exchanged, key: Option<&Sealed>, other: Option<&Sealed>) -> Option<(Session, PathBuf)> {
    let (at, theirs) = crate::store::helpers::exchanged(t, how, key, other)?;
    let mut s = Session::new(at.mailbox);
    s.path = at.path;
    s.mailbox_changed();
    Some((s, theirs))
}

/// [`crate::store::helpers::with_lines`], with the mailbox open in a session.
#[cfg(unix)]
fn with_lines(t: &Temp) -> (PathBuf, Session, Mailbox) {
    let (path, _, mb) = crate::store::helpers::with_lines(t);
    let s = session_at(&path);
    (path, s, mb)
}

/// A look into what is at its path by then, to say what opening it would do, doesn't move the open mailbox there.
#[test]
fn a_look_into_a_file_moves_no_open_mailbox() {
    let t = Temp::new("own-look");
    let path = t.file();
    save(&path, &secret_mailbox(4)).unwrap();
    let mut mb = open(&path).unwrap().mailbox;
    let theirs = t.0.join("theirs.mailcraft");
    save(&theirs, &secret_mailbox(2)).unwrap();
    fs::rename(&path, t.0.join("mailbox.mailcraft.away")).unwrap();
    if !can_link(&theirs, &path) {
        return;
    }
    let before = around(&t.0);
    crate::cmd::file::servers_in(&serde_json::json!({"path": path.to_string_lossy()}));
    let _ = crate::io::open_path(&path);
    touch(&mut mb);
    assert!(save(&path, &mb).unwrap_err().contains(ELSEWHERE));
    assert!(around(&t.0) == before);
}

/// Its owner is told that nothing is removed from a content folder that is a link.
#[test]
fn a_content_folder_that_is_a_link_is_told() {
    let t = Temp::new("own-content");
    let path = t.file();
    save(&path, &secret_mailbox(3)).unwrap();
    let mut s = Session::empty();
    s.path = Some(path.clone());
    sweep(&path, Duration::ZERO).unwrap();
    assert!(s.take_refused_documents().named.is_empty());
    let away = t.0.join("away");
    fs::rename(blob_dir(&path), &away).unwrap();
    assert!(link(&away, &blob_dir(&path)));
    sweep(&path, Duration::ZERO).unwrap();
    let said = s.take_refused_documents().named;
    assert!(said.len() == 1 && said[0].said.contains("removes nothing from it"), "{said:?}");
}

/// While it isn't known where a mailbox is, neither its backup nor the report of an import is written in the
/// folder that has its name; found again, they are beside it.
#[test]
fn nothing_new_is_put_beside_a_mailbox_that_is_out_of_reach() {
    for how in [Exchanged::Aside, Exchanged::Gone] {
        for t in Temp::either_way(&format!("own-out-of-reach-{how:?}")) {
            let Some((s, theirs)) = exchanged(&t, how, None, None) else { return };
            let before = snapshot(&theirs);
            let report = crate::import_pst::report::Report { file: "old.pst".into(), ..Default::default() };
            let written = crate::import_pst::write_report(&s, &report);
            let backup = crate::cmd::graph_switch::prepare_backup(&s, 1).map(|(at, _)| at);
            assert!(snapshot(&theirs) == before, "{how:?}: {written:?}");
            if how == Exchanged::Aside && cfg!(unix) {
                let own = |at: &Path| at.parent() == fs::canonicalize(t.0.join("mail (old)")).ok().as_deref();
                assert!(own(Path::new(&written.unwrap())) && own(&backup.unwrap()), "{how:?}");
            } else {
                assert_eq!(written, None, "{how:?}");
                assert!(backup.unwrap_err().to_string().contains(ELSEWHERE), "{how:?}");
            }
        }
    }
}

/// The folder of an open mailbox, or its file, was exchanged, and the very next thing done is one that writes or
/// removes something beside it: each looks where the mailbox is first, and none does it beside the one that has
/// its name.
#[test]
fn whatever_comes_first_after_an_exchange_leaves_the_other_folder_alone() {
    use crate::dav_raw::{self, Store};
    const HREF: &str = "/cal/a.ics";
    type First = fn(&Session, &Path);
    let ways: &[(&str, First)] = &[
        ("stash", |_, path| drop(stash(path, &Digest::of(b"written ahead"), b"written ahead"))),
        ("stash messages", |_, path| {
            let mut new: Vec<Arc<Message>> = secret_mailbox(4).messages.values().cloned().collect();
            drop(stash_messages(&Written::beside(path), &mut new));
        }),
        ("sweep", |_, path| drop(sweep(path, Duration::ZERO))),
        ("forget", |_, path| {
            forget_when_saved(path, 1, [ContentRef { sha256: Digest::of(b"spare").bytes(), len: 5 }]);
            forget_due(path, 1);
        }),
        ("take away what no mailbox names", |_, path| {
            remove_unwritten(path);
        }),
        ("documents: keep", |_, path| {
            Store::open(path, 5).keep(HREF, "\"1\"", "BEGIN:VCALENDAR", 0, &std::collections::HashMap::new);
        }),
        ("documents: drop one", |_, path| dav_raw::drop_one(path, 5, HREF)),
        ("documents: drop all", |_, path| dav_raw::drop_all(path, 5)),
        ("documents: drop all, by its place", |_, path| dav_raw::drop_all(&opened_by(path), 5)),
        ("documents: sweep", |_, path| dav_raw::sweep(path, 5, &std::collections::HashSet::new())),
        ("documents: try removals again", |_, path| dav_raw::retry_removals(path)),
        ("cards: keep", |_, path| {
            crate::dav_cards::Cards::open(path, 5).keep(HREF, "\"1\"", "BEGIN:VCARD");
        }),
        ("cards: drop one", |_, path| crate::dav_cards::Cards::open(path, 5).drop_one(HREF)),
        ("cards: sweep", |_, path| crate::dav_cards::sweep(path, 5, &std::collections::HashSet::new())),
        ("words: remove", |_, path| drop(crate::words::remove(path))),
        ("words: open", |s, path| {
            let mut words = crate::words::Words::open(path, s.mailbox.messages.values().cloned().collect());
            words.wait();
            assert!(words.lock().is_some(), "it is kept in memory");
        }),
        ("look beside", |_, path| convert::look_beside(path)),
        ("look later", |_, path| convert::look_later(path)),
        ("remove what is left", |_, path| drop(convert::remove_left(path))),
        ("set it aside", |_, path| drop(convert::set_aside(path))),
        ("encrypt", |_, path| {
            let key = Sealed::new();
            drop(convert::encrypt(path, key.id, &key.key, &shown(path), &ConvertProgress::default()));
        }),
        ("decrypt", |_, path| drop(convert::decrypt(path, &Default::default(), &ConvertProgress::default()))),
        ("save", |_, path| drop(save(path, &secret_mailbox(1)))),
        ("the content of another", |_, path| {
            let other = path.ancestors().nth(2).unwrap().join("other.mailcraft");
            save(&other, &secret_mailbox(2)).unwrap();
            drop(copy_content(&other, path, &open(&other).unwrap().mailbox));
        }),
        ("the report of an import", |s, _| {
            crate::import_pst::write_report(s, &crate::import_pst::report::Report { file: "old.pst".into(), ..Default::default() });
        }),
        ("backup", |s, path| {
            if let Ok((to, copy)) = crate::cmd::graph_switch::prepare_backup(s, 1) {
                drop(save_copy(path, &to, &copy));
            }
        }),
        ("go back", |_, path| drop(crate::store_before::put_back(path, "9.9.9"))),
    ];
    // (Whether this one is encrypted, and the other; and whether there is a mailbox there.)
    let wrong = Mutex::new(Vec::new());
    let kinds = [(false, false, true), (false, false, false), (true, false, true), (true, true, true)];
    let one = |name: &str, first: First, how: Exchanged, (sealed, other_sealed, has_file): (bool, bool, bool)| {
        let why = format!("{name}, {how:?}, encrypted: {sealed}, the other: {other_sealed}, a mailbox there: {has_file}");
        let t = Temp::in_memory(&format!("own-first-{}-{how:?}-{sealed}-{other_sealed}-{has_file}", name.replace([' ', ':', ','], "-")));
        let (key, other) = (Sealed::new(), Sealed::new());
        let Some((s, theirs)) = exchanged(&t, how, sealed.then_some(&key), other_sealed.then_some(&other)) else { return };
        let (path, there) = (s.path.clone().unwrap(), theirs.join("m.mailcraft"));
        not_asked_since(&path);
        let spare = blob_file(&there, b"spare");
        fs::create_dir_all(spare.parent().unwrap()).unwrap();
        fs::write(&spare, "spare").unwrap();
        let documents = |end: &str| {
            for dir in ["5", "5/cards", "5.gone-1-2-3"] {
                let dir = beside(&there, end).join(dir);
                fs::create_dir_all(&dir).unwrap();
                for name in [dav_raw::name_of(HREF), "a".repeat(64)] {
                    fs::write(dir.join(name), "theirs").unwrap();
                }
            }
        };
        fs::write(beside(&there, WORDS), "their words").unwrap();
        fs::copy(&there, beside(&there, ".before-9.9.9")).unwrap();
        STOP_AT.set(1);
        let more = Sealed::new();
        let begun = if other_sealed {
            convert::decrypt(&there, &Default::default(), &ConvertProgress::default())
        } else {
            convert::encrypt(&there, more.id, &more.key, &shown(&there), &ConvertProgress::default())
        };
        assert!(begun.is_err());
        STOP_AT.set(0);
        assert!(convert::unfinished(&there), "{why}");
        documents(PLAIN_DAV);
        documents(SEALED_DAV);
        if !has_file {
            fs::remove_file(&there).unwrap();
        }
        let _ = fs::remove_file(crate::mailbox_lock::lock_path(&there));
        let before = all_of(&theirs);
        first(&s, &path);
        dav_raw::settle();
        let now = all_of(&theirs);
        let differs: Vec<_> = before.keys().chain(now.keys()).filter(|f| before.get(*f) != now.get(*f)).collect();
        if !differs.is_empty() {
            lock(&wrong).push(format!("{why}: {differs:?}"));
        }
    };
    let mut cases = Vec::new();
    for (name, first) in ways {
        for how in [Exchanged::Aside, Exchanged::Gone, Exchanged::File] {
            cases.extend(kinds.map(|kind| (*name, *first, how, kind)));
        }
    }
    in_turns(&cases, |&(name, first, how, kind)| one(name, first, how, kind));
    let wrong = lock(&wrong);
    assert!(wrong.is_empty(), "{} of {}:\n{}", wrong.len(), cases.len(), wrong.join("\n"));
}

/// The index of the words is let go of while the window is out of sight, and opened again: with the mailbox's file
/// or its folder exchanged meanwhile, nothing of it is written beside the one that has its name, and an index
/// there stays as it is, whether or not it can be read.
#[test]
fn an_index_opened_again_after_an_exchange_leaves_the_other_one_alone() {
    for how in [Exchanged::File, Exchanged::Aside, Exchanged::Gone] {
        for sealed in [false, true] {
            for has_index in [false, true] {
                let why = format!("{how:?}, encrypted: {sealed}, an index there: {has_index}");
                let t = Temp::new(&format!("own-words-again-{how:?}-{sealed}-{has_index}"));
                let key = Sealed::new();
                let index = |path: &Path, mb: &Mailbox| {
                    let mut words = crate::words::Words::open(path, mb.messages.values().cloned().collect());
                    words.wait();
                    assert!(words.lock().is_some(), "{why}");
                };
                let Some((s, theirs)) = exchanged(&t, how, sealed.then_some(&key), None) else { return };
                let (path, there) = (s.path.clone().unwrap(), theirs.join("m.mailcraft"));
                if has_index {
                    index(&there, &open(&there).unwrap().mailbox);
                    assert!(words_file(&there).is_file());
                }
                not_asked_since(&path);
                let before = all_of(&theirs);
                index(&path, &s.mailbox);
                assert!(all_of(&theirs) == before, "{why}");
                assert!(!sealed || files(&t.0).iter().all(|(f, _)| f.starts_with(&theirs) || !f.to_string_lossy().ends_with(WORDS)), "{why}");
            }
        }
    }
}

/// With the folder of an open mailbox exchanged for another, it is kept elsewhere all the same, with all that
/// can still be read, and what can't is said; nothing goes into the other folder.
#[test]
fn a_mailbox_whose_folder_was_exchanged_is_kept_elsewhere() {
    for how in [Exchanged::Led, Exchanged::Aside, Exchanged::Gone] {
        for sealed in [false, true] {
            let why = format!("{how:?}, sealed: {sealed}");
            let t = Temp::new(&format!("own-exchanged-{how:?}-{sealed}"));
            let key = Sealed::new();
            let key = sealed.then_some(&key);
            let Some((mut s, theirs)) = exchanged(&t, how, key, None) else { return };
            let before = snapshot(&theirs);
            let dir = t.0.join("kept");
            fs::create_dir(&dir).unwrap();
            let new = dir.join("new.mailcraft");
            clear_cache();
            // (The other mailbox's two messages have the very header lines of this one's first two: read there, by
            // what they are, when its own folder is gone. Not with the key of an encrypted one.)
            let blocks = blocks_on_disk(&s.mailbox).saturating_sub(if sealed { 0 } else { 2 });
            let r = s.run("file.saveAs", &serde_json::json!({"path": new.to_string_lossy()})).unwrap_or_else(|e| panic!("{why}: {e}"));
            // (A folder is found again where it was moved to by what it is, which only Unix tells.)
            let whole = how == Exchanged::Led || (how == Exchanged::Aside && cfg!(unix));
            let missing = r["unavailable"].as_u64().unwrap() as usize;
            assert_eq!(missing == 0, whole, "{why}: {r}");
            assert_eq!(s.path.as_deref(), Some(&*new), "{why}");
            // (Opening counts no header lines: the message is as one read before they were kept.)
            is_whole(&new, &s.mailbox, key, missing.saturating_sub(blocks), &why);
            if sealed {
                assert_nothing_in_the_clear(&dir, &s.mailbox);
            }
            assert!(snapshot(&theirs) == before, "{why}");
        }
    }
}

/// A look into what is at the place of an open encrypted mailbox by then, as for the question an agent's
/// `file.open` asks, takes nothing of its key away, nor gives it another's: its documents and the mailbox kept
/// elsewhere are encrypted with its own.
#[test]
fn a_look_takes_no_key_from_an_open_mailbox() {
    for (how, there) in
        [(Exchanged::Led, false), (Exchanged::Led, true), (Exchanged::Aside, false), (Exchanged::Aside, true), (Exchanged::Gone, false)]
    {
        let why = format!("{how:?}, another encrypted there: {there}");
        let t = Temp::new(&format!("own-key-{how:?}-{there}"));
        let (key, other) = (Sealed::new(), Sealed::new());
        let Some((mut s, theirs)) = exchanged(&t, how, Some(&key), there.then_some(&other)) else { return };
        let path = s.path.clone().unwrap();
        let before = snapshot(&theirs);
        open_to_look(&path).unwrap_or_else(|e| panic!("{why}: {e}"));
        crate::cmd::file::servers_in(&serde_json::json!({"path": path.to_string_lossy()}));
        let _ = convert::left_behind(&path);
        let _ = is_locked(&path);
        assert!(
            crate::cmd::file::servers_in(&serde_json::json!({"path": path.to_string_lossy()})) != "(the file can't be read)",
            "{why}: it can be looked at"
        );
        assert_eq!(sealed_id(&path).unwrap(), Some(key.id), "{why}: it says its own");
        assert!(!convert::removable(&path) && convert::remove_left(&path).is_err() && convert::set_aside(&path).is_err(), "{why}");
        // A document that comes in now.
        crate::dav_raw::Store::open(&path, 5).keep("/cal/a.ics", "\"1\"", SECRETS[0], 0, &HashMap::new);
        crate::dav_raw::settle();
        assert!(snapshot(&theirs) == before, "{why}: nothing is written there");
        let dir = t.0.join("kept");
        fs::create_dir(&dir).unwrap();
        let new = dir.join("new.mailcraft");
        s.run("file.saveAs", &serde_json::json!({"path": new.to_string_lossy()})).unwrap_or_else(|e| panic!("{why}: {e}"));
        assert_eq!(sealed_id(&new).unwrap(), Some(key.id), "{why}");
        for dir in [dir, t.0.join("disk"), t.0.join("mail (old)")] {
            if dir.exists() {
                assert_nothing_in_the_clear(&dir, &s.mailbox);
            }
        }
        assert!(snapshot(&theirs) == before, "{why}");
    }
}

/// A piece of content that is missing is no reason not to keep the rest elsewhere.
#[test]
fn a_mailbox_with_content_missing_is_kept_elsewhere() {
    let t = Temp::new("own-missing");
    let path = t.file();
    save(&path, &secret_mailbox(4)).unwrap();
    let mut s = session_at(&path);
    let blob = files(&blob_dir(&path)).into_iter().map(|(f, _)| f).find(|f| f.file_name().unwrap().len() == 64).unwrap();
    fs::remove_file(blob).unwrap();
    let new = t.0.join("new.mailcraft");
    let r = s.run("file.save", &serde_json::json!({"path": new.to_string_lossy()})).unwrap();
    let missing = r["unavailable"].as_u64().unwrap() as usize;
    assert!(missing > 0);
    is_whole(&new, &s.mailbox, None, missing, "one gone");
}

/// The place of a mailbox saved for the first time is the one that was chosen: a link put there while its
/// content is copied isn't followed.
#[test]
fn a_first_save_follows_no_link_put_there_since() {
    // (Right after the look that found nothing there, or once its content is copied.)
    for (way, early) in ["file.save", "new", "backup"].into_iter().flat_map(|way| [(way, true), (way, false)]) {
        for (sealed, to) in [(false, "a file"), (false, "a mailbox"), (false, "nothing"), (true, "a file"), (true, "a mailbox"), (true, "nothing")] {
            let why = format!("{way}, sealed: {sealed}, to {to}, early: {early}");
            let t = Temp::new(&format!("own-first-{way}-{sealed}-{}-{early}", to.len()));
            let path = t.file();
            save(&path, &secret_mailbox(4)).unwrap();
            let key = Sealed::new();
            if sealed {
                key.encrypt(&path);
            }
            if way == "new" && sealed {
                continue;
            }
            // (`new`: kept in no file yet, with everything in memory.)
            let mut s = if way == "new" { Session::new(secret_mailbox(4)) } else { session_at(&path) };
            let was = s.path.clone();
            let (new, theirs) = (t.0.join("new.mailcraft"), t.0.join("theirs"));
            match to {
                "a file" => fs::write(&theirs, THEIRS).unwrap(),
                "a mailbox" => drop(save(&theirs, &secret_mailbox(2)).unwrap()),
                _ => {}
            }
            if !can_link(&theirs, &t.0.join("mailbox.mailcraft.probe")) {
                return;
            }
            let before = fs::read(&theirs).ok();
            let (at, lead) = (new.clone(), theirs.clone());
            let hook = if early { &BEFORE_PLACE } else { &BEFORE_SAVE };
            hook.set(Some(Box::new(move || assert!(link(&lead, &at)))));
            let done = match way {
                "file.save" | "new" => s.run("file.save", &serde_json::json!({"path": new.to_string_lossy()})).map(|_| ()).map_err(|e| e.to_string()),
                _ => save_copy(&path, &new, &s.mailbox).map(|_| ()),
            };
            assert!(hook.take().is_none(), "{why}: it was saved");
            assert!(fs::read(&theirs).ok() == before, "{why}: {done:?}");
            assert!(!beside(&theirs, PLAIN).exists() || to == "a mailbox", "{why}");
            // (Refused, or the link was replaced in the place that was chosen.)
            if done.is_ok() {
                assert!(fs::symlink_metadata(&new).unwrap().is_file(), "{why}");
            } else {
                assert_eq!(s.path, was, "{why}: it stays where it was");
                touch(&mut s.mailbox);
                if let Some(was) = was {
                    save(&was, &s.mailbox).unwrap();
                }
            }
        }
    }
}

/// Nothing is saved where a link leads to nothing, by a name its owner gave either.
#[test]
fn nothing_is_saved_where_a_link_leads_to_nothing() {
    for command in ["file.save", "file.saveAs"] {
        let t = Temp::new(&format!("own-nowhere-{command}"));
        let path = t.file();
        save(&path, &secret_mailbox(3)).unwrap();
        let mut s = session_at(&path);
        let (new, nowhere) = (t.0.join("new.mailcraft"), t.0.join("nowhere"));
        if !can_link(&nowhere, &new) {
            return;
        }
        let said = s.run(command, &serde_json::json!({"path": new.to_string_lossy()})).unwrap_err().to_string();
        assert!(said.contains("nowhere") && !nowhere.exists() && s.path.as_deref() == Some(&*path), "{command}: {said}");
        assert!(!beside(&new, PLAIN).exists() && !beside(&nowhere, PLAIN).exists());
    }
}

/// A one-file copy can have the name of an encrypted mailbox that was there in this run and is gone.
#[test]
fn a_copy_takes_the_name_of_an_encrypted_mailbox_that_is_gone() {
    let t = Temp::new("own-gone-sealed");
    let (path, old) = (t.file(), t.0.join("old.mailcraft"));
    save(&path, &secret_mailbox(3)).unwrap();
    save(&old, &secret_mailbox(2)).unwrap();
    Sealed::new().encrypt(&old);
    left(&old);
    let mut s = session_at(&path);
    let to = serde_json::json!({"path": old.to_string_lossy()});
    assert!(s.run("file.saveAs", &to).unwrap_err().to_string().contains("encrypted mailbox is kept there"));
    // (With what says that an encrypted one was there: beside that, a file in the clear is asked about first.)
    fs::remove_file(&old).unwrap();
    fs::remove_file(beside(&old, convert::NOTE)).unwrap();
    fs::remove_dir_all(beside(&old, seal::FOLDER)).unwrap();
    s.run("file.saveAs", &to).unwrap();
    assert_eq!((sealed_id(&old).unwrap(), open(&old).unwrap().mailbox.messages.len()), (None, 3));
}

/// A move that fails leaves nothing at the new place, the documents that went ahead of it included.
#[cfg(unix)]
#[test]
fn a_move_that_fails_leaves_no_documents_behind() {
    for sealed in [false, true] {
        let t = Temp::new(&format!("own-half-{sealed}"));
        let path = t.file();
        save(&path, &secret_mailbox(3)).unwrap();
        let documents = beside(&path, PLAIN_DAV).join("5");
        fs::create_dir_all(&documents).unwrap();
        fs::write(documents.join("a".repeat(64)), "0\ndocument").unwrap();
        if sealed {
            Sealed::new().encrypt(&path);
        }
        let mut s = session_at(&path);
        let before = files(&t.0).len();
        // (So long a name that what is beside the file fits, and what the file is first written as doesn't.)
        let new = t.0.join(format!("{}.mailcraft", "n".repeat(230)));
        assert!(s.run("file.save", &serde_json::json!({"path": new.to_string_lossy()})).is_err());
        assert_eq!(files(&t.0).len(), before);
        for end in [PLAIN, PLAIN_DAV, seal::FOLDER, SEALED_DAV] {
            assert!(!beside(&new, end).exists(), "sealed: {sealed}: {end}");
        }
    }
}

/// For a name MailCraft picks by itself a link is something that is there, also one that leads nowhere.
#[test]
fn a_link_that_leads_nowhere_is_no_free_name() {
    let t = Temp::new("own-free");
    let path = t.file();
    let name = |n: u32| {
        crate::cmd::graph_switch::backup_path(&path, "2026-10-16").filter(|p| n == 0 || *p != t.0.join("mailbox (backup 2026-10-16).mailcraft"))
    };
    let first = name(0).unwrap();
    if !can_link(&t.0.join("nowhere"), &first) {
        return;
    }
    assert!(!nothing_at(&first));
    assert!(name(0).is_some_and(|p| p != first));
    save(&path, &secret_mailbox(2)).unwrap();
    assert!(save_copy(&path, &first, &open(&path).unwrap().mailbox).is_err());
    assert!(!t.0.join("nowhere").exists());
}

/// A mailbox kept elsewhere never takes the place of another encrypted one, nor its key.
#[test]
fn a_mailbox_kept_elsewhere_takes_no_other_encrypted_ones_place() {
    for sealed in [false, true] {
        let t = Temp::new(&format!("own-other-{sealed}"));
        let path = t.file();
        save(&path, &secret_mailbox(3)).unwrap();
        let (key, other) = (Sealed::new(), Sealed::new());
        if sealed {
            key.encrypt(&path);
        }
        let theirs = t.0.join("theirs.mailcraft");
        save(&theirs, &secret_mailbox(2)).unwrap();
        other.encrypt(&theirs);
        let before = around(&t.0);
        let mut s = session_at(&path);
        let to = serde_json::json!({"path": theirs.to_string_lossy()});
        assert!(s.run("file.save", &to).unwrap_err().to_string().contains("encrypted mailbox is kept there"), "sealed: {sealed}");
        assert!(around(&t.0) == before && s.path.as_deref() == Some(&*path));
        // Gone since, it leaves no key behind for the one that comes to its name.
        fs::remove_file(&theirs).unwrap();
        fs::remove_dir_all(beside(&theirs, seal::FOLDER)).unwrap();
        s.run("file.save", &to).unwrap();
        assert_eq!(sealed_id(&theirs).unwrap(), sealed.then_some(key.id));
    }
}

/// With nothing to save, another mailbox can be opened and a new one begun wherever the open one's name leads.
#[test]
fn a_mailbox_with_nothing_to_save_gives_way() {
    for command in ["file.new", "file.open"] {
        let t = Temp::new(&format!("own-way-{command}"));
        let Some((mut s, theirs)) = exchanged(&t, Exchanged::Aside, None, None) else { return };
        let path = s.path.clone().unwrap();
        let document = theirs.join("m.mailcraft.dav/5").join("a".repeat(64));
        fs::create_dir_all(document.parent().unwrap()).unwrap();
        fs::write(&document, "0\ntheirs").unwrap();
        is_followed(&path);
        let params = serde_json::json!({"path": path.to_string_lossy()});
        s.dirty = true;
        assert!(s.run(command, &params).unwrap_err().to_string().contains(ELSEWHERE), "{command}: not with changes to lose");
        s.dirty = false;
        let before = snapshot(&theirs);
        s.run(command, &params).unwrap();
        if command == "file.open" {
            assert_eq!(s.mailbox.messages.len(), 2, "the one there now");
            touch(&mut s.mailbox);
            save(&path, &s.mailbox).unwrap();
        } else {
            assert!(snapshot(&theirs) == before);
        }
        crate::dav_raw::settle();
        assert_eq!(fs::read(&document).unwrap(), b"0\ntheirs", "{command}: its documents");
    }
}

/// A way a mailbox is written, by the name `crates/engine/tests/deleting_sites.rs` lists its calls under, and
/// where it goes: to its own place, or to the new one it is given.
type Way = (&'static str, bool, fn(&mut Session, &Path, &Path) -> Result<PathBuf, String>);

fn run(s: &mut Session, command: &str, v: serde_json::Value) -> Result<(), String> {
    s.run(command, &v).map(|_| ()).map_err(|e| e.to_string())
}

const WAYS: &[Way] = &[
    ("save", true, |s, path, _| save(path, &s.mailbox).map(|_| path.into())),
    ("file.save", true, |s, path, _| run(s, "file.save", serde_json::json!({})).map(|()| path.into())),
    ("saver", true, |s, path, _| {
        let saver = Saver::spawn(|| {}).unwrap();
        saver.submit(path, &s.mailbox, 1);
        saver.flush();
        saver.reports().into_iter().last().unwrap().result.map(|_| path.into())
    }),
    ("before another", true, |s, path, _| {
        (s.dirty, s.path) = (true, Some(path.into()));
        is_followed(path);
        run(s, "file.new", serde_json::json!({})).map(|()| path.into())
    }),
    ("elsewhere", false, |s, _, new| run(s, "file.save", serde_json::json!({"path": new})).map(|()| new.into())),
    ("save as", false, |s, _, new| run(s, "file.saveAs", serde_json::json!({"path": new})).map(|()| new.into())),
    ("unsaved", false, |s, _, new| crate::cmd::file::keep_unsaved(s, new.parent()).map(|(at, ..)| at)),
    ("backup", false, |s, path, new| save_copy(path, new, &s.mailbox).map(|_| new.into())),
];

/// Whatever way a mailbox is written, it lands in its own place or the new one it was given, encrypted as it
/// was and with its own key (but for the one-file copy its owner makes of an encrypted one, `file.saveAs`);
/// with its folder exchanged for another's nothing goes there.
#[test]
fn every_way_a_mailbox_is_written_lands_in_its_place() {
    for (name, own, write) in WAYS {
        for sealed in [false, true] {
            for how in [None, Some(Exchanged::Led), Some(Exchanged::Aside), Some(Exchanged::Gone)] {
                for there in [false, true] {
                    let why = format!("{name}, sealed: {sealed}, {how:?}, another encrypted there: {there}");
                    let t = Temp::new(&format!("own-ways-{}-{sealed}-{how:?}-{there}", name.replace(' ', "-")));
                    let (key, other) = (Sealed::new(), Sealed::new());
                    let mine = sealed.then_some(&key);
                    let (mut s, theirs) = match how {
                        None => {
                            let path = t.file();
                            save(&path, &secret_mailbox(5)).unwrap();
                            if sealed {
                                key.encrypt(&path);
                            }
                            let mut s = session_at(&path);
                            touch(&mut s.mailbox);
                            s.mailbox_changed();
                            fs::create_dir(t.0.join("theirs")).unwrap();
                            (s, t.0.join("theirs"))
                        }
                        Some(how) => match exchanged(&t, how, mine, there.then_some(&other)) {
                            Some(it) => it,
                            None => return,
                        },
                    };
                    let documents = theirs.join("m.mailcraft.dav/5");
                    fs::create_dir_all(&documents).unwrap();
                    fs::write(documents.join("a".repeat(64)), "0\ntheirs").unwrap();
                    let (path, before, mb) = (s.path.clone().unwrap(), snapshot(&theirs), s.mailbox.clone());
                    fs::create_dir(t.0.join("new")).unwrap();
                    let new = t.0.join("new").join("new.mailcraft");
                    let done = write(&mut s, &path, &new);
                    assert!(snapshot(&theirs) == before, "{why}");
                    // (What was in the folder that is gone is missing; nothing else is.)
                    let whole = how != Some(Exchanged::Gone) && (cfg!(unix) || how != Some(Exchanged::Aside));
                    if *name == "backup" && !whole {
                        // A backup that would lack anything isn't made, and leaves nothing.
                        assert!(done.is_err() && nothing_at(&new), "{why}: {done:?}");
                        continue;
                    }
                    if *own && how.is_some() {
                        assert!(done.unwrap_err().contains(ELSEWHERE), "{why}");
                        // (What removes MailCraft's data keeps this key.)
                        assert_eq!(out_of_sight(&path), Some(mine.map(|k| k.id)), "{why}");
                        continue;
                    }
                    let at = done.unwrap_or_else(|e| panic!("{why}: {e}"));
                    let real = fs::canonicalize(at.parent().unwrap()).unwrap();
                    let unsaved_beside =
                        *name == "unsaved" && how != Some(Exchanged::Gone) && how.is_some() && (cfg!(unix) || how == Some(Exchanged::Led));
                    let at_home = *own || unsaved_beside;
                    assert_eq!(real == fs::canonicalize(new.parent().unwrap()).unwrap(), !at_home, "{why}: {}", at.display());
                    chosen_anew(&at);
                    clear_cache();
                    let one_file = *name == "save as" && how.is_none();
                    assert_eq!(sealed_id(&at).unwrap(), mine.filter(|_| !one_file).map(|k| k.id), "{why}: its key");
                    if sealed && !one_file {
                        assert_nothing_in_the_clear(&real, &mb);
                    }
                    let mut opened = open(&at).unwrap();
                    assert_eq!(opened.mailbox.messages.len(), mb.messages.len(), "{why}");
                    if whole {
                        assert_eq!(opened.unavailable, 0, "{why}");
                        load_all(&at, &mut opened.mailbox).unwrap_or_else(|e| panic!("{why}: {e}"));
                    }
                    let content =
                        |m: &Arc<Message>| !m.body.text.is_empty() && m.body.html.is_some() && m.attachments.iter().all(|a| !a.data.is_empty());
                    assert_eq!(opened.mailbox.messages.values().all(content), whole, "{why}: its content");
                    if how.is_some() {
                        // The one there now, opened by the same name, keeps all that is its own.
                        open(&path).unwrap_or_else(|e| panic!("{why}: {e}"));
                        assert!(snapshot(&theirs) == before, "{why}: opened by the same name");
                    } else if *name == "backup" && !sealed {
                        // Encrypted after a backup was made beside it, it leaves nothing in the clear.
                        let _ = fs::remove_dir_all(t.0.join("new"));
                        save_copy(&path, &crate::cmd::graph_switch::backup_path(&path, "2026-10-16").unwrap(), &mb).unwrap();
                        key.encrypt(&path);
                        assert_nothing_in_the_clear(&t.0, &mb);
                    }
                }
            }
        }
    }
}

/// A mailbox has several names, and none is lost when its folder is moved with a link left behind: with that link
/// turned to another folder, none of them leads there, whichever was asked in between.
#[cfg(unix)]
#[test]
fn a_mailbox_keeps_every_name_it_was_opened_by() {
    for sealed in [false, true] {
        for first in [0, 1, 2] {
            for asked in [0, 1, 2] {
                let why = format!("encrypted: {sealed}, asked first by {first}, then by {asked}");
                let name = format!("own-names-kept-{sealed}-{first}-{asked}");
                for t in [Temp::in_memory(&name), Temp::in_memory(&format!("{name}-itself")).below_a_link()] {
                    let (disk, theirs, key) = (t.0.join("disk"), t.0.join("theirs"), Sealed::new());
                    fs::create_dir_all(disk.join("mail")).unwrap();
                    fs::create_dir(&theirs).unwrap();
                    let (real, there) = (disk.join("mail/m.mailcraft"), theirs.join("m.mailcraft"));
                    save(&real, &secret_mailbox(3)).unwrap();
                    save(&there, &secret_mailbox(2)).unwrap();
                    fs::create_dir_all(beside(&there, PLAIN_DAV).join("5")).unwrap();
                    fs::write(beside(&there, PLAIN_DAV).join("5/x"), "theirs").unwrap();
                    if sealed {
                        key.encrypt(&real);
                    }
                    chosen_anew(&real);
                    assert!(link(&disk, &t.0.join("link")));
                    assert!(link(&real, &t.0.join("m.mailcraft")));
                    let path = if first == 2 { t.0.join("m.mailcraft") } else { t.0.join("link/mail/m.mailcraft") };
                    let mut s = session_at(&path);
                    let names = [path.clone(), crate::dav_raw::place(&real), settled_at(&path)];
                    for moved in ["mail2", "mail3"] {
                        let is = if moved == "mail2" { "mail" } else { "mail2" };
                        fs::rename(disk.join(is), disk.join(moved)).unwrap();
                        let _ = fs::remove_file(disk.join("mail"));
                        assert!(link(&disk.join(moved), &disk.join("mail")));
                        assert!(!is_elsewhere(&names[first]), "{why}");
                    }
                    fs::remove_file(disk.join("mail")).unwrap();
                    assert!(link(&theirs, &disk.join("mail")));
                    let before = all_of(&theirs);
                    touch(&mut s.mailbox);
                    assert!(save(&path, &s.mailbox).unwrap_err().contains(ELSEWHERE), "{why}");
                    let mut words = crate::words::Words::open(&names[asked], s.mailbox.messages.values().cloned().collect());
                    words.wait();
                    crate::dav_raw::drop_all(&names[asked], 5);
                    crate::dav_raw::settle();
                    drop(words);
                    assert!(all_of(&theirs) == before && names.iter().all(|name| is_elsewhere(name)), "{why}");
                }
            }
        }
    }
}

/// With the folder of a mailbox gone, a document kept for it makes none of its name: that would be taken for it.
#[test]
fn a_document_makes_no_folder_for_a_mailbox_that_is_away() {
    let t = Temp::new("own-no-folder");
    let (dir, far) = (t.0.join("mail"), t.0.join("far"));
    fs::create_dir(&dir).unwrap();
    fs::create_dir(&far).unwrap();
    let path = dir.join("m.mailcraft");
    save(&path, &mailbox(3)).unwrap();
    let mut s = session_at(&path);
    fs::rename(&dir, far.join("mail")).unwrap();
    crate::dav_raw::Store::open(&path, 5).keep("/a.ics", "\"1\"", "BEGIN:VCALENDAR", 0, &HashMap::new);
    crate::dav_cards::Cards::open(&path, 5).keep("/a.vcf", "\"1\"", "BEGIN:VCARD");
    crate::dav_raw::settle();
    assert!(!dir.exists());
    touch(&mut s.mailbox);
    assert!(save(&path, &s.mailbox).is_err());
    // (A drive that is back.)
    fs::rename(far.join("mail"), &dir).unwrap();
    save(&path, &s.mailbox).unwrap();
}

/// Kept elsewhere from a folder that was moved, with another in its place, it has all its header lines.
#[cfg(unix)]
#[test]
fn header_lines_come_along_from_a_folder_found_away() {
    for linked in [true, false] {
        let t = Temp::new(&format!("followed-away-{linked}"));
        let (path, mut s, mb) = with_lines(&t);
        let (dir, theirs) = (t.0.join("mail"), t.0.join("theirs"));
        fs::create_dir(&theirs).unwrap();
        fs::rename(&dir, t.0.join("mail (old)")).unwrap();
        if linked {
            assert!(link(&theirs, &dir));
        } else {
            fs::rename(&theirs, &dir).unwrap();
        }
        assert!(is_elsewhere(&path));
        let new = t.0.join("new.mailcraft");
        let said = s.run("file.saveAs", &serde_json::json!({"path": new.to_string_lossy()})).unwrap();
        assert_eq!(said["unavailable"], 0);
        assert!(lines(&new) == lines_in(&mb), "linked: {linked}");
    }
}
