// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A session on a mailbox kept on disk (`mailcraft-store`, which has the tests of the storage
//! itself): what its commands read back, keep, count and ask for again.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use mailcraft_model::{Address, Attachment, ContentRef, Id, Mailbox, Message};
use serde_json::{Value, json};

use crate::Session;
use crate::io::{BackgroundSave, OpenProgress};
use crate::store::helpers::*;
use crate::store::*;

#[path = "store_bench_tests.rs"]
mod bench_tests;

#[path = "store_session_tests.rs"]
mod in_session;

#[path = "store_shown_tests.rs"]
mod shown;

#[path = "store_undo_body_tests.rs"]
mod undo_body;

#[path = "store_self_sent_tests.rs"]
mod self_sent;

#[path = "store_history_memory_tests.rs"]
mod history_memory;

#[path = "store_fetch_budget_tests.rs"]
mod fetch_budget;

#[path = "store_waiting_rules_tests.rs"]
mod waiting_rules;

#[path = "store_launch_tests.rs"]
mod launch;

#[path = "store_hidden_tests.rs"]
mod hidden;

#[path = "store_drawn_tests.rs"]
mod drawn;

#[path = "store_headers_tests.rs"]
mod headers;

#[path = "store_original_tests.rs"]
mod original;

#[path = "store_lost_content_tests.rs"]
mod lost_content;

#[path = "store_unreadable_tests.rs"]
mod unreadable;

#[path = "store_removed_tests.rs"]
mod removed_tests;

#[cfg(unix)]
#[path = "store_planted_tests.rs"]
mod planted;

#[path = "stored_place_tests.rs"]
mod place_tests;

#[path = "store_own_tests.rs"]
mod own_word;

#[path = "stored_sealed_tests.rs"]
mod sealed;

/// The copy made before a switch to Graph, with why there is none in English.
fn save_copy(from: &Path, to: &Path, mailbox: &Mailbox) -> Result<u64, String> {
    crate::cmd::graph_switch::save_copy(from, to, mailbox).map_err(|e| e.to_string())
}

/// #649: Save As onto the file the mailbox is kept in (the dialog suggests its name) must be a
/// save, not the one-file form written over it.
#[test]
fn save_as_onto_the_mailbox_in_use_never_writes_the_one_file_form() {
    let tmp = Temp::new("saveas-home");
    own::TEST_SETTINGS.set(Some(tmp.0.join("settings")));
    let home = tmp.file();
    let mut s = Session::new(mailbox(12));
    s.run("file.save", &json!({"path": home})).unwrap();
    assert!(blob_dir(&home).is_dir());
    // The same file under another spelling, too.
    let dotted = tmp.0.join(".").join(home.file_name().unwrap());
    for target in [home.clone(), dotted] {
        let r = s.run("file.saveAs", &json!({"path": target})).unwrap();
        assert_eq!((r["copy"].as_bool(), s.path.as_deref()), (Some(false), Some(home.as_path())));
        let head = fs::read(&home).unwrap();
        assert!(!head.starts_with(b"{"), "the one-file form was written over the mailbox");
        assert!(blob_dir(&home).is_dir());
        let mut t = Session::empty();
        t.run("file.open", &json!({"path": home})).unwrap();
        assert!(t.loaded_mailbox().unwrap() == s.mailbox);
    }
}

#[test]
fn one_self_contained_file_still_works_everywhere() {
    // What the browser keeps and what Save Mailbox As writes: one file, attachments inside.
    let mb = mailbox(12);
    let bytes = crate::io::write_mailbox(&mb).unwrap();
    assert!(crate::io::read_mailbox(&bytes).unwrap() == mb);
    let mut s = Session::new(mb.clone());
    // Without a place for files `file.save` answers the bytes; they open again by themselves.
    let saved = s.run("file.save", &json!({})).unwrap();
    assert_eq!((saved["name"].as_str(), saved.get("path")), (Some("mailbox.mailcraft"), None));
    assert!(s.dirty || s.path.is_none());
    let mut other = Session::empty();
    other.run("file.open", &json!({"name": "mailbox.mailcraft", "data": saved["data"]})).unwrap();
    // (From bytes anybody may have made, so what came with them is noted.)
    (other.mailbox.from_file, other.mailbox.mail_from_file) = Default::default();
    assert!(other.mailbox == mb && other.path.is_none());

    // `file.saveAs` writes that one file; a mailbox with no place yet lives there from then on.
    let tmp = Temp::new("single");
    let copy = tmp.0.join("copy.mailcraft");
    let r = s.run("file.saveAs", &json!({"path": copy})).unwrap();
    assert_eq!((r["copy"].as_bool(), s.path.as_deref(), s.dirty), (Some(false), Some(copy.as_path()), false));
    assert!(crate::io::read_mailbox(&fs::read(&copy).unwrap()).unwrap() == mb);
    assert!(!blob_dir(&copy).exists());
    assert_eq!(files(&tmp.0).len(), 1, "no temporary file stays behind");

    // `file.save` keeps the mailbox in the form with a content folder, here and from now on.
    let home = tmp.file();
    let first = *s.mailbox.messages.keys().next().unwrap();
    s.run("mail.markRead", &json!({"id": first})).unwrap();
    let r = s.run("file.save", &json!({"path": home})).unwrap();
    assert!(r["blobs"].as_u64().unwrap() > 0 && s.path.as_deref() == Some(home.as_path()) && !s.dirty);
    assert!(blob_dir(&home).is_dir());
    // From a mailbox that has its place, Save As is a copy: saving goes on at home.
    let export = tmp.0.join("export.mailcraft");
    let r = s.run("file.saveAs", &json!({"path": export})).unwrap();
    assert_eq!((r["copy"].as_bool(), s.path.as_deref()), (Some(true), Some(home.as_path())));
    assert!(crate::io::read_mailbox(&fs::read(&export).unwrap()).unwrap() == s.mailbox);
    // Both open by path, and say what they hold.
    for file in [&home, &export] {
        let mut t = Session::empty();
        let r = t.run("file.open", &json!({"path": file})).unwrap();
        assert_eq!((r["messages"].as_u64(), r["unavailable"].as_u64()), (Some(12), Some(0)));
        (t.mailbox.from_file, t.mailbox.mail_from_file) = Default::default();
        assert!(t.loaded_mailbox().unwrap() == s.mailbox && t.path.as_deref() == Some(file.as_path()));
    }
    assert!(s.run("file.open", &json!({"path": tmp.0.join("nothing.mailcraft")})).is_err());
    assert!(s.run("file.open", &json!({"path": tmp.0.join("message.eml")})).unwrap_err().to_string().contains("File › Import"));
}

#[test]
fn a_missing_content_folder_never_stops_the_mailbox_from_opening() {
    let tmp = Temp::new("missing");
    let path = tmp.file();
    let mb = mailbox(12);
    save(&path, &mb).unwrap();
    let away = tmp.0.join("elsewhere");
    fs::rename(blob_dir(&path), &away).unwrap();

    let opened = open(&path).unwrap();
    assert_eq!((opened.unavailable, opened.deferred, opened.loaded), (8 + 6 + 3 + 2, 0, 0));
    assert_eq!(opened.mailbox.messages.len(), 12);
    for (id, m) in &mb.messages {
        let got = opened.mailbox.message(*id).unwrap();
        // Everything that isn't content is there; text that was outside says it is unavailable,
        // an attachment keeps its name, type and size with nothing in it.
        assert_eq!((&got.subject, &got.from, got.date, got.attachments.len()), (&m.subject, &m.from, m.date, m.attachments.len()));
        assert_eq!(got.body.text, if m.body.text.len() > INLINE_MAX { UNAVAILABLE } else { m.body.text.as_str() });
        assert_eq!(got.body.html, None);
        assert_eq!(
            got.kept.as_ref().is_some_and(|k| k.failed),
            m.body.text.len() > INLINE_MAX || m.body.html.as_ref().is_some_and(|h| h.len() > INLINE_MAX)
        );
        for (a, b) in got.attachments.iter().zip(&m.attachments) {
            assert_eq!((&a.name, &a.mime, a.size()), (&b.name, &b.mime, b.size()));
            assert_eq!(a.data.as_slice(), if b.data.len() > INLINE_MAX { &[][..] } else { b.data.as_slice() });
        }
    }
    // Asked for, a part that isn't there says so, and the message isn't asked again.
    let mut s = Session::new(opened.mailbox.clone());
    s.path = Some(path.clone());
    let with_file = first_with(&s.mailbox, |m| m.attachments.iter().any(|a| !a.is_loaded()));
    let index = s.mailbox.message(with_file).unwrap().attachments.iter().position(|a| !a.is_loaded()).unwrap();
    assert!(s.content(with_file, crate::Part::Attachment(index)).unwrap_err().to_string().contains("missing"));
    let lost = first_with(&s.mailbox, |m| m.body.text == UNAVAILABLE);
    assert!(!s.needs_load_for_display(lost) && s.load_for_display(lost) == Ok(false));

    // Working on (a message read, a save) keeps what the file said about the content, so the
    // folder turning up again brings everything back.
    let mut edited = opened.mailbox.clone();
    let id = first_with(&edited, |m| m.body.text == UNAVAILABLE);
    edited.message_mut(id).unwrap().read = true;
    // A message written anew meanwhile is new content: the HTML that went with its old text
    // isn't put beside the new one. Its file, which nobody touched, is still its file.
    let rewritten = first_with(&edited, |m| m.subject == "Message 0");
    edited.message_mut(rewritten).unwrap().body.text = "Written anew.".into();
    // A message whose other fields change (its Message-ID, say) is still that message: what it
    // carries about its content goes with it.
    let renamed = first_with(&edited, |m| m.subject == "Message 2");
    edited.message_mut(renamed).unwrap().message_id = "somebody-else@mail.example.org".into();
    let saved = save(&path, &edited).unwrap();
    assert!(saved.bytes > 0 && saved.blobs == 0 && !blob_dir(&path).exists());
    fs::rename(&away, blob_dir(&path)).unwrap();
    let mut whole_again = mb.clone();
    whole_again.message_mut(id).unwrap().read = true;
    whole_again.message_mut(rewritten).unwrap().body = mailcraft_model::Body { text: "Written anew.".into(), html: None };
    whole_again.message_mut(renamed).unwrap().message_id = "somebody-else@mail.example.org".into();
    let mut back = open(&path).unwrap();
    assert_eq!(back.unavailable, 0);
    load(&path, &mut back);
    assert!(back.mailbox == whole_again);
    assert!(!back.mailbox.message(rewritten).unwrap().attachments[0].data.is_empty());
}

#[test]
fn replacing_the_mailbox_does_not_wait_out_a_save_in_the_background() {
    let tmp = Temp::new("busy");
    let path = tmp.file();
    save(&path, &mailbox(4)).unwrap();
    let mut s = Session::new(open(&path).unwrap().mailbox);
    s.path = Some(path.clone());
    let id = first_with(&s.mailbox, |m| !m.read);
    s.run("mail.markRead", &json!({"id": id})).unwrap();
    let changed = s.mailbox.clone();
    let saver = Saver::spawn(|| {}).unwrap();
    saver.follow(&path);

    // The file is busy for a long while (held here, as a long save or a sweep of a large content
    // folder holds it): File › New gives up after a moment, and the mailbox stays open as it is.
    // (The window doesn't even ask while its saver is at it: it runs the command afterwards.)
    let t = Instant::now();
    let error = while_busy(&path, || s.run("file.new", &json!({})).unwrap_err().to_string());
    assert!(t.elapsed() < Duration::from_secs(10));
    assert!(error.contains("still being saved"), "{error}");
    assert!(s.mailbox == changed && s.path.as_deref() == Some(path.as_path()));
    // Once it is done, the same goes through, and writes the last changes first.
    s.run("file.new", &json!({})).unwrap();
    assert!(open(&path).unwrap().mailbox == changed);
}

/// #470: File › New and File › Open, run by a script, save the message being written to Drafts
/// first, as #442's commands do, and that draft is in the file of the mailbox left behind;
/// `discard` lets it go.
#[test]
fn another_mailbox_saves_the_message_being_written_to_drafts_first() {
    let tmp = Temp::new("replace-compose");
    let (home, other) = (tmp.file(), tmp.0.join("other.mailcraft"));
    save_single(&other, &mailbox(4)).unwrap();
    let saver = Saver::spawn(|| {}).unwrap();
    saver.follow(&home);
    let draft = |subject: &str| {
        let mb = open(&home).unwrap().mailbox;
        mb.messages.values().any(|m| m.draft && m.subject == subject)
    };
    for (n, (id, params)) in [("file.new", json!({})), ("file.open", json!({"path": other}))].into_iter().enumerate() {
        save(&home, &crate::sample::mailbox(1_791_993_600, 0)).unwrap();
        let mut s = Session::new(open(&home).unwrap().mailbox);
        s.path = Some(home.clone());
        let subject = format!("Half written {n}");
        s.run("mail.new", &json!({})).unwrap();
        s.run("compose.set", &json!({"to": "ada@example.org", "subject": subject, "body": "Not done yet"})).unwrap();
        s.run(id, &params).unwrap();
        assert!(s.compose.is_none(), "{id}");
        assert!(draft(&subject), "{id}: saved to Drafts in the mailbox left");
        // Let go of when the caller says so.
        save(&home, &crate::sample::mailbox(1_791_993_600, 0)).unwrap();
        let mut s = Session::new(open(&home).unwrap().mailbox);
        s.path = Some(home.clone());
        s.run("mail.new", &json!({})).unwrap();
        s.run("compose.set", &json!({"subject": "Let go"})).unwrap();
        let mut params = params.clone();
        params["discard"] = json!(true);
        s.run(id, &params).unwrap();
        assert!(!draft("Let go"), "{id}: discarded");
    }
}

#[test]
fn replacing_a_mailbox_a_host_keeps_saved_writes_its_last_changes_first() {
    let tmp = Temp::new("replace");
    own::TEST_SETTINGS.set(Some(tmp.0.join("settings")));
    let (home, other) = (tmp.file(), tmp.0.join("other.mailcraft"));
    save(&home, &mailbox(8)).unwrap();
    save_single(&other, &mailbox(4)).unwrap();
    let change = |s: &mut Session| {
        let id = first_with(&s.mailbox, |m| !m.read);
        s.run("mail.markRead", &json!({"id": id})).unwrap();
        s.mailbox.clone()
    };

    // A program that saves when it is told to (the CLI, a script): opening another mailbox
    // leaves the first as it was on disk, as before.
    let mut s = Session::new(open(&home).unwrap().mailbox);
    s.path = Some(home.clone());
    let changed = change(&mut s);
    s.run("file.open", &json!({"path": other})).unwrap();
    assert!(open(&home).unwrap().mailbox != changed);

    // A host that keeps the file up to date by itself: what it hadn't written yet is written
    // before the mailbox is replaced, by File › Open and by File › New.
    let saver = Saver::spawn(|| {}).unwrap();
    saver.follow(&home);
    for replace in [("file.open", json!({"path": other})), ("file.new", json!({})), ("file.open", json!({"path": home}))] {
        let mut s = Session::new(open(&home).unwrap().mailbox);
        s.path = Some(home.clone());
        let changed = change(&mut s);
        s.run(replace.0, &replace.1).unwrap();
        assert!(open(&home).unwrap().mailbox == changed, "{}", replace.0);
        // Opening the file the mailbox is kept in shows what was just written, not what was
        // there before.
        if replace.1["path"] == json!(home) {
            assert!(s.mailbox == changed);
        }
    }
    // When that can't be done the mailbox stays open, changes and all.
    let mut s = Session::new(open(&home).unwrap().mailbox);
    s.path = Some(home.clone());
    let inbox = s.mailbox.inbox().unwrap();
    let extra = noise(55, 20_000);
    s.mailbox
        .add_message(Message {
            folder: inbox,
            attachments: vec![Attachment::new("x.bin", "application/octet-stream", extra.clone())],
            ..Default::default()
        })
        .unwrap();
    s.mailbox_changed();
    let kept = s.mailbox.clone();
    fs::create_dir_all(blob_file(&home, &extra).join("in the way")).unwrap();
    let error = s.run("file.new", &json!({})).unwrap_err().to_string();
    assert!(error.contains("couldn't be saved first"), "{error}");
    assert!(s.mailbox == kept && s.path.as_deref() == Some(home.as_path()));
}

/// A budget that holds the bodies of the `n` newest messages of `mb` and no more.
fn budget_for_newest(mb: &Mailbox, n: usize) -> u64 {
    newest_first(mb).iter().take(n).map(|id| body_outside(mb.message(*id).unwrap())).sum()
}

/// Parts of `mb` kept outside the mailbox file: bodies and attachments over [`INLINE_MAX`].
fn parts_outside(mb: &Mailbox) -> usize {
    mb.messages
        .values()
        .map(|m| {
            usize::from(m.body.text.len() > INLINE_MAX)
                + usize::from(m.body.html.as_ref().is_some_and(|h| h.len() > INLINE_MAX))
                + m.attachments.iter().filter(|a| a.data.len() > INLINE_MAX).count()
        })
        .sum()
}

/// A session on the mailbox at `path`, opened with a budget for the bodies of its `newest` messages.
fn session_on(path: &Path, mb: &Mailbox, newest: usize) -> (Session, Opened) {
    let opened = with_budget(budget_for_newest(mb, newest), || open(path).unwrap());
    let mut s = Session::new(opened.mailbox.clone());
    s.path = Some(path.to_path_buf());
    (s, opened)
}

#[test]
fn content_beyond_the_budget_stays_on_disk_and_comes_when_wanted() {
    let tmp = Temp::new("budget");
    let path = tmp.file();
    let mb = mailbox(24);
    save(&path, &mb).unwrap();
    let before = files(&blob_dir(&path));
    clear_cache();

    let (mut s, opened) = session_on(&path, &mb, 6);
    let order = newest_first(&mb);
    // Every message is there with everything but its content; the six newest have their bodies,
    // the older ones have their bodies named on them; every attachment waits on disk.
    assert_eq!((opened.unavailable, opened.loaded + opened.deferred), (0, parts_outside(&mb)));
    let body_parts =
        |m: &Message| usize::from(m.body.text.len() > INLINE_MAX) + usize::from(m.body.html.as_ref().is_some_and(|h| h.len() > INLINE_MAX));
    assert_eq!(opened.loaded, order.iter().take(6).map(|id| body_parts(mb.message(*id).unwrap())).sum::<usize>());
    for (rank, id) in order.iter().enumerate() {
        let (was, now) = (mb.message(*id).unwrap(), s.mailbox.message(*id).unwrap());
        assert_eq!((&now.subject, &now.from, now.date, now.attachments.len()), (&was.subject, &was.from, was.date, was.attachments.len()));
        assert_eq!(now.size(), was.size(), "message {id}");
        if rank < 6 || body_outside(was) == 0 {
            assert!(now.body == was.body && !now.body_is_kept(), "message {id} (rank {rank}) has its body");
        } else {
            // (A short text is in the mailbox file itself; its HTML waits.)
            let text = if was.body.text.len() > INLINE_MAX { "" } else { was.body.text.as_str() };
            assert!(now.body_is_kept() && now.body.text == text && now.body.html.is_none(), "message {id} (rank {rank}) waits");
            assert_eq!(now.kept.as_ref().unwrap().len(), body_outside(was));
        }
        for (a, b) in now.attachments.iter().zip(&was.attachments) {
            assert_eq!((a.is_loaded(), a.size()), (b.data.len() <= INLINE_MAX, b.data.len()));
        }
    }

    // Asked for, a part comes as it was, whether a body or a file, and the same file once.
    let oldest = *order.last().unwrap();
    let was = mb.message(oldest).unwrap();
    assert_eq!(s.content(oldest, crate::Part::Text).unwrap().as_slice(), was.body.text.as_bytes());
    assert!(s.needs_load_for_display(oldest));
    assert_eq!(s.load_for_display(oldest), Ok(true));
    assert!(s.mailbox.message(oldest).unwrap().body == was.body && !s.needs_load_for_display(oldest));
    let with_shared: Vec<Id> = mb.messages.values().filter(|m| m.attachments.iter().any(|a| a.name == "shared.pdf")).map(|m| m.id).collect();
    let fetched: Vec<Arc<Vec<u8>>> = with_shared
        .iter()
        .map(|id| {
            let i = s.mailbox.message(*id).unwrap().attachments.iter().position(|a| a.name == "shared.pdf").unwrap();
            s.content(*id, crate::Part::Attachment(i)).unwrap()
        })
        .collect();
    assert!(fetched.iter().all(|b| b.as_slice() == noise(7, 40_000).as_slice()) && Arc::ptr_eq(&fetched[0], &fetched[1]));
    assert!(cached_bytes() >= 40_000);
    // The whole of a message, in the mailbox itself.
    let with_file = first_with(&mb, |m| m.attachments.iter().any(|a| a.data.len() > INLINE_MAX) && !order[..6].contains(&m.id));
    assert_eq!(s.load_where(with_file, |_| true), Ok(true));
    assert!(s.mailbox.message(with_file).unwrap() == mb.message(with_file).unwrap());
    assert_eq!(s.load_where(with_file, |_| true), Ok(false));

    // A file whose bytes aren't what its name says is refused, however right its length.
    let victim = first_with(&mb, |m| m.attachments.iter().any(|a| a.name.starts_with("file-")) && m.id != with_file);
    let data = &mb.message(victim).unwrap().attachments[0].data;
    let file = blob_file(&path, data);
    let mut spoiled = data.as_ref().clone();
    spoiled[100] ^= 0x55;
    fs::write(&file, &spoiled).unwrap();
    let refused = s.content(victim, crate::Part::Attachment(0)).unwrap_err().to_string();
    assert!(refused.contains("damaged"), "{refused}");
    fs::write(&file, data.as_slice()).unwrap();

    // Saved after all that, the file names the same content as before, writes none of it again,
    // and a sweep takes nothing.
    s.mailbox.message_mut(oldest).unwrap().read = true;
    let saved = save(&path, &s.mailbox).unwrap();
    assert!(saved.blobs == 0 && saved.bytes > 0, "{saved:?}");
    assert_eq!(files(&blob_dir(&path)), before);
    assert_eq!(sweep(&path, Duration::ZERO).unwrap().removed, 0);
    let mut expect = mb.clone();
    expect.message_mut(oldest).unwrap().read = true;
    assert!(whole(&path) == expect);
    // Opened with room for everything, the bodies are all there at once.
    let roomy = with_budget(1 << 30, || open(&path).unwrap());
    assert!(roomy.mailbox.messages.values().all(|m| !m.body_is_kept()));
}

#[test]
fn what_is_missing_is_counted_and_what_is_merely_on_disk_is_not() {
    let tmp = Temp::new("missing-few");
    let path = tmp.file();
    let mb = mailbox(24);
    save(&path, &mb).unwrap();
    clear_cache();
    let order = newest_first(&mb);
    // Two files and the text of an old message go missing.
    let gone_files: Vec<Id> =
        mb.messages.values().filter(|m| m.attachments.iter().any(|a| a.name.starts_with("file-"))).map(|m| m.id).take(2).collect();
    for id in &gone_files {
        fs::remove_file(blob_file(&path, &mb.message(*id).unwrap().attachments[0].data)).unwrap();
    }
    let old_text = *order.iter().rev().find(|id| mb.message(**id).unwrap().body.text.len() > INLINE_MAX).unwrap();
    fs::remove_file(blob_file(&path, mb.message(old_text).unwrap().body.text.as_bytes())).unwrap();

    let (mut s, opened) = session_on(&path, &mb, 3);
    assert_eq!(opened.unavailable, 3);
    assert_eq!(opened.loaded + opened.deferred + opened.unavailable, parts_outside(&mb));
    // The text that is missing says so, and isn't asked for again; its HTML, if any, stays named.
    let m = s.mailbox.message(old_text).unwrap();
    assert_eq!(m.body.text, UNAVAILABLE);
    assert!(m.kept.as_ref().is_some_and(|k| k.failed && k.text.is_some()) && !m.body_is_kept() && !s.needs_load_for_display(old_text));
    // A missing file says so when it is wanted; one that is there comes.
    let err = s.content(gone_files[0], crate::Part::Attachment(0)).unwrap_err().to_string();
    assert!(err.contains("missing"), "{err}");
    let there = first_with(&mb, |m| m.attachments.iter().any(|a| a.name.starts_with("file-")) && !gone_files.contains(&m.id));
    assert_eq!(s.content(there, crate::Part::Attachment(0)).unwrap().as_slice(), mb.message(there).unwrap().attachments[0].data.as_slice());
    // An old body that is there and wanted comes, and says so once it is missing.
    let old_ok = *order.iter().rev().find(|id| **id != old_text && mb.message(**id).unwrap().body.text.len() > INLINE_MAX).unwrap();
    fs::remove_file(blob_file(&path, mb.message(old_ok).unwrap().body.text.as_bytes())).unwrap();
    let err = s.load_for_display(old_ok).unwrap_err().to_string();
    assert!(err.contains("missing"), "{err}");
    let m = s.mailbox.message(old_ok).unwrap();
    assert!(m.body.text == UNAVAILABLE && m.kept.as_ref().is_some_and(|k| k.failed) && !s.needs_load_for_display(old_ok));
    // Saved, everything the file named is named still: content that turns up again is found.
    save(&path, &s.mailbox).unwrap();
    let again = with_budget(budget_for_newest(&mb, 3), || open(&path).unwrap());
    assert_eq!(again.unavailable, 4);
}

#[test]
fn a_search_reads_the_bodies_it_lacks_newest_first_and_says_what_it_left() {
    let tmp = Temp::new("search");
    let path = tmp.file();
    let mut mb = mailbox(24);
    let order = newest_first(&mb);
    let old = *order.iter().rev().find(|id| mb.message(**id).unwrap().body.text.len() > INLINE_MAX).unwrap();
    let text = mb.message(old).unwrap().body.text.clone();
    mb.message_mut(old).unwrap().body.text = format!("{text}The word zymurgy appears here only.\n");
    save(&path, &mb).unwrap();
    clear_cache();

    let (mut s, _) = session_on(&path, &mb, 4);
    let kept_bodies = s.mailbox.messages.values().filter(|m| m.body_is_kept()).count();
    assert!(kept_bodies >= 8);
    // Headers alone need nothing read; a word in the text brings the older bodies in.
    s.view.search = "from:ada".into();
    assert!(s.rows().len() == 24 && s.unsearched == 0);
    assert_eq!(s.mailbox.messages.values().filter(|m| m.body_is_kept()).count(), kept_bodies);
    s.view.search = "zymurgy".into();
    let rows = s.rows();
    assert_eq!((rows.len(), rows[0].id, s.unsearched), (1, old, 0));
    assert!(s.mailbox.messages.values().all(|m| !m.body_is_kept()));

    // Out of time, the search goes with what it has and says how much it didn't get to.
    let (mut hurried, _) = session_on(&path, &mb, 4);
    hurried.search_time = Duration::ZERO;
    hurried.view.search = "zymurgy".into();
    assert_eq!((hurried.rows().len(), hurried.unsearched), (0, kept_bodies));
    // Given time again, it finishes.
    hurried.search_time = Duration::from_secs(30);
    hurried.view.search = "zymurgy ".into();
    assert_eq!((hurried.rows().len(), hurried.unsearched), (1, 0));
}

#[test]
fn forwarding_exporting_and_sending_carry_what_is_on_disk() {
    let tmp = Temp::new("carry");
    let path = tmp.file();
    let mb = mailbox(24);
    save(&path, &mb).unwrap();
    clear_cache();
    let (mut s, _) = session_on(&path, &mb, 2);
    let order = newest_first(&mb);
    let id = *order.iter().rev().find(|id| mb.message(**id).unwrap().attachments.iter().any(|a| a.data.len() > INLINE_MAX)).unwrap();
    let was = mb.message(id).unwrap();
    assert!(s.mailbox.message(id).unwrap().body_is_kept() && !s.mailbox.message(id).unwrap().is_loaded());

    // Forwarded: the files go with it, and the quoted text is the text.
    s.run("mail.forward", &json!({"id": id})).unwrap();
    let c = s.compose.clone().unwrap();
    assert_eq!(
        c.attachments.iter().map(|a| a.data.as_slice()).collect::<Vec<_>>(),
        was.attachments.iter().map(|a| a.data.as_slice()).collect::<Vec<_>>()
    );
    // (An original in HTML is carried below the owner's text; one in plain text is in it.)
    let quoted = c.quote.as_ref().map_or_else(|| c.body.plain(), |q| q.text.clone());
    // (An original in HTML is quoted as its HTML reads, line breaks aside, never as its text part.)
    let said = was.body.html.as_deref().map_or_else(|| was.body.text.clone(), mailcraft_html::to_text);
    let squash = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(c.attachments.iter().all(Attachment::is_loaded) && squash(&quoted).contains(&squash(said.trim())), "{quoted}");
    s.run("compose.discard", &json!({})).unwrap_or_default();

    // Exported as .eml: the files are in it.
    let eml = s.run("file.exportMessage", &json!({"id": id})).unwrap();
    let parsed = mailcraft_mime_model::parse(&crate::cmd::base64_decode(eml["data"].as_str().unwrap()).unwrap());
    assert_eq!(
        parsed.attachments.iter().map(|a| a.data.as_slice()).collect::<Vec<_>>(),
        was.attachments.iter().map(|a| a.data.as_slice()).collect::<Vec<_>>()
    );
    assert_eq!(parsed.body.text.trim(), was.body.text.trim());
    // A folder as .mbox too.
    let mbox = s.run("file.exportFolder", &json!({"id": was.folder})).unwrap();
    let all = mailcraft_mime_model::parse_mbox(&crate::cmd::base64_decode(mbox["data"].as_str().unwrap()).unwrap());
    assert_eq!(all.len(), 24);
    assert!(all.iter().all(|m| m.attachments.iter().all(|a| !a.data.is_empty())));

    // What goes to a server goes whole; a message whose file can't be read stays here.
    let outbox = vec![Message::clone(s.mailbox.message(id).unwrap())];
    let loaded = s.loaded_outbox(outbox.clone());
    assert!(loaded[0].is_loaded());
    assert_eq!(loaded[0].attachments[0].data, was.attachments[0].data);
    // What the host makes of the copy, Encrypted, reaches the message itself (CodeRabbit on #1116).
    loaded[0].sealed.put(mailcraft_model::Original::new(b"sealed".to_vec()).unwrap());
    assert!(s.mailbox.message(id).unwrap().sealed.take().is_some(), "one slot");
    fs::remove_file(blob_file(&path, &was.attachments[0].data)).unwrap();
    clear_cache();
    assert!(s.loaded_outbox(outbox).is_empty());
    fs::write(blob_file(&path, &was.attachments[0].data), was.attachments[0].data.as_slice()).unwrap();
    // A synchronisation's request takes the Outbox through the same door.
    let mut imap = Session::new(s.mailbox.clone());
    imap.path = s.path.clone();
    imap.mailbox.accounts.iter_mut().for_each(|a| a.kind = mailcraft_model::AccountKind::Imap);
    let outbox_folder = imap.mailbox.folder_of_kind(was.account, mailcraft_model::FolderKind::Outbox).unwrap();
    imap.mailbox.move_message(id, outbox_folder).unwrap();
    // (A message moved into an Outbox is held, not sent, until Send Again: #607.)
    imap.mailbox.message_mut(id).unwrap().held.clear();
    let request = crate::cmd::account::sync_request(&imap, was.account).unwrap();
    assert!(request.outbox.len() == 1 && request.outbox[0].id == id && request.outbox[0].is_loaded());

    // Saved as one file, or saved to another place, the mailbox takes everything along.
    let single = tmp.0.join("single.mailcraft");
    s.run("file.saveAs", &json!({"path": single})).unwrap();
    assert!(crate::io::read_mailbox(&fs::read(&single).unwrap()).unwrap() == mb);
    let other = tmp.0.join("elsewhere").join("mailbox.mailcraft");
    fs::create_dir_all(other.parent().unwrap()).unwrap();
    s.run("file.save", &json!({"path": other})).unwrap();
    assert!(whole(&other) == mb && files(&blob_dir(&other)).len() == files(&blob_dir(&path)).len());
    // The mailbox in memory still waits for most of its content: nothing was read for keeps.
    assert!(s.mailbox.messages.values().any(|m| !m.is_loaded()));
}

#[test]
fn what_a_command_reads_of_a_message_is_fetched_from_disk() {
    let tmp = Temp::new("commands");
    let path = tmp.file();
    let mb = mailbox(24);
    save(&path, &mb).unwrap();
    clear_cache();
    // Nothing of any body in memory (a budget of one byte).
    let mut s = Session::new(with_budget(1, || open(&path).unwrap()).mailbox);
    s.path = Some(path.clone());
    let id = first_with(&mb, |m| m.body.text.len() > INLINE_MAX && m.attachments.iter().any(|a| a.data.len() > INLINE_MAX));
    let was = mb.message(id).unwrap();
    assert!(s.mailbox.message(id).unwrap().body_is_kept());
    // `mail.get` (what an agent reads) has the text, not an empty body.
    let got = s.run("mail.get", &json!({"id": id})).unwrap();
    assert_eq!(got["body"].as_str(), Some(was.body.text.as_str()));
    // Saving an attachment writes its bytes.
    let index = was.attachments.iter().position(|a| a.data.len() > INLINE_MAX).unwrap();
    assert!(!s.mailbox.message(id).unwrap().attachments[index].is_loaded());
    let out = tmp.0.join("saved.bin");
    s.run("mail.saveAttachment", &json!({"id": id, "index": index, "path": out})).unwrap();
    assert_eq!(fs::read(&out).unwrap(), *was.attachments[index].data);
    // A meeting made from an older message carries its text.
    let older = *newest_first(&mb).iter().rev().find(|i| **i != id && mb.message(**i).unwrap().body.text.len() > INLINE_MAX).unwrap();
    assert!(s.mailbox.message(older).unwrap().body_is_kept());
    let made = s.run("calendar.fromMessage", &json!({"id": older})).unwrap();
    let event = made["id"].as_u64().or_else(|| made["event"].as_u64()).unwrap();
    // (What the reading pane shows of it: its HTML, when it has some.)
    assert_eq!(s.mailbox.event(event).unwrap().description, crate::cmd::item_from_message::text_of(&s, mb.message(older).unwrap()));
    // So does an appointment a message dropped on Calendar starts with (#873).
    let dropped = s.run("mail.itemFromMessage", &json!({"id": older, "as": "appointment"})).unwrap();
    let text = crate::cmd::item_from_message::text_of(&s, mb.message(older).unwrap());
    assert_eq!(dropped["description"].as_str(), Some(text.as_str()));
    assert!(!text.is_empty());
    // A content file that has gone is said, never written as an empty file.
    fs::remove_file(blob_file(&path, &was.attachments[index].data)).unwrap();
    clear_cache();
    let mut fresh = Session::new(with_budget(1, || open(&path).unwrap()).mailbox);
    fresh.path = Some(path.clone());
    let err = fresh.run("mail.saveAttachment", &json!({"id": id, "index": index, "path": tmp.0.join("gone.bin")})).unwrap_err();
    assert!(err.to_string().contains("missing") && !tmp.0.join("gone.bin").exists(), "{err}");
}

/// The files inside an attached message kept on disk (#3026) are read from its bytes there; one
/// whose content file has gone is still marked (nothing of it is read for that), and its list is
/// refused, never given as having no files.
#[test]
fn the_files_inside_an_attached_message_kept_on_disk_are_read_from_it() {
    use crate::cmd::mail::attached_tests::{forwarded, plans_pdf};
    let tmp = Temp::new("attached");
    let path = tmp.file();
    let mut mb = Mailbox::with_local_account("Avery Quinn", "avery@example.org");
    let inbox = mb.inbox().unwrap();
    let eml = forwarded(&plans_pdf());
    assert!(eml.len() > INLINE_MAX);
    let m = Message {
        folder: inbox,
        subject: "Fw: The plans".into(),
        attachments: vec![Attachment::new("The plans.eml", "message/rfc822", eml.clone())],
        ..Default::default()
    };
    let id = mb.add_message(m).unwrap();
    save(&path, &mb).unwrap();
    clear_cache();
    let mut s = Session::new(with_budget(1, || open(&path).unwrap()).mailbox);
    s.path = Some(path.clone());
    assert!(!s.mailbox.message(id).unwrap().attachments[0].is_loaded());
    let got = s.run("mail.get", &json!({"id": id})).unwrap();
    assert_eq!(got["attachments"][0]["attachedMessage"], true);
    let got = s.run("mail.get", &json!({"id": id, "index": 0})).unwrap();
    assert_eq!(got["attachments"][0]["name"], "plans.pdf");
    let saved = s.run("mail.saveAttachment", &json!({"id": id, "index": 0, "inner": 0})).unwrap();
    assert_eq!(crate::cmd::base64_decode(saved["data"].as_str().unwrap()).unwrap(), plans_pdf());
    // Nothing of it was kept in memory for it.
    assert!(!s.mailbox.message(id).unwrap().attachments[0].is_loaded());
    fs::remove_file(blob_file(&path, &eml)).unwrap();
    clear_cache();
    let mut fresh = Session::new(with_budget(1, || open(&path).unwrap()).mailbox);
    fresh.path = Some(path.clone());
    let got = fresh.run("mail.get", &json!({"id": id})).unwrap();
    assert_eq!(got["attachments"][0]["attachedMessage"], true);
    assert!(fresh.run("mail.get", &json!({"id": id, "index": 0})).is_err());
    assert!(fresh.run("mail.saveAttachment", &json!({"id": id, "index": 0, "inner": 0})).is_err());
}

#[test]
fn a_picture_that_can_t_be_read_is_asked_for_once_not_every_frame() {
    let tmp = Temp::new("picture");
    let path = tmp.file();
    let mut mb = Mailbox::with_local_account("Avery Quinn", "avery@example.org");
    let inbox = mb.inbox().unwrap();
    let picture = Attachment { content_id: "logo@x.example".into(), inline: true, ..Attachment::new("logo.png", "image/png", noise(5, 9_000)) };
    let id = mb
        .add_message(Message {
            folder: inbox,
            subject: "With a picture".into(),
            body: mailcraft_model::Body { text: "See the logo.".into(), html: Some("<p><img src=\"cid:logo@x.example\"></p>".into()) },
            attachments: vec![picture.clone()],
            ..Default::default()
        })
        .unwrap();
    save(&path, &mb).unwrap();
    clear_cache();
    let mut s = Session::new(open(&path).unwrap().mailbox);
    s.path = Some(path.clone());
    fs::remove_file(blob_file(&path, &picture.data)).unwrap();
    // Shown, the picture is wanted; it isn't there, which is said once.
    assert!(s.needs_load_for_display(id));
    assert!(s.load_for_display(id).unwrap_err().to_string().contains("missing"));
    assert!(!s.needs_load_for_display(id));
    // Opened anew (the file back where it belongs), it is asked for again and comes.
    fs::write(blob_file(&path, &picture.data), picture.data.as_slice()).unwrap();
    s.replace_mailbox(open(&path).unwrap().mailbox, Some(path.clone()));
    assert!(s.needs_load_for_display(id) && s.load_for_display(id) == Ok(true));
    assert_eq!(s.mailbox.message(id).unwrap().attachments[0].data, picture.data);
}

#[test]
fn what_a_session_brings_in_stays_within_its_budget_and_comes_back_when_wanted() {
    // Whatever the machine, what a mailbox brings in when it opens is modest.
    assert!(body_budget() <= MAX_CONTENT && MAX_CONTENT <= 256 << 20 && CACHE_MAX <= 128 << 20);
    let tmp = Temp::new("evict");
    let path = tmp.file();
    let mut mb = mailbox(24);
    save(&path, &mb).unwrap();
    clear_cache();
    let mut s = session_without_bodies(&path);
    let kept: Vec<Id> = newest_first(&mb).into_iter().filter(|id| s.mailbox.message(*id).unwrap().body_is_kept()).collect();
    assert!(kept.len() > 8);
    // Room for about three bodies.
    let largest = kept.iter().map(|id| body_outside(mb.message(*id).unwrap())).max().unwrap();
    s.loaded_budget = largest * 3;
    for id in &kept {
        s.sel.messages = vec![*id];
        assert_eq!(s.load_for_display(*id), Ok(true));
        assert!(s.mailbox.message(*id).unwrap().body == mb.message(*id).unwrap().body);
        assert!(s.resident_bytes() <= s.loaded_budget + largest * 2, "{} bytes kept", s.resident_bytes());
    }
    // The first ones went back to disk; the last one shown is in memory.
    let in_memory = |s: &Session| kept.iter().filter(|id| !s.mailbox.message(**id).unwrap().body_is_kept()).count();
    assert!(in_memory(&s) < kept.len() / 2, "{} of {} still in memory", in_memory(&s), kept.len());
    assert!(!s.mailbox.message(*kept.last().unwrap()).unwrap().body_is_kept());
    let first = kept[0];
    assert!(s.mailbox.message(first).unwrap().body_is_kept() && s.needs_load_for_display(first));
    // Wanted again, it comes back as it was.
    s.sel.messages = vec![first];
    assert_eq!(s.load_for_display(first), Ok(true));
    assert!(s.mailbox.message(first).unwrap().body == mb.message(first).unwrap().body);

    // A body changed since the last save is never let go of; the rest saves as it was.
    let changed = kept[1];
    s.sel.messages.clear();
    s.load_where(changed, |_| true).unwrap();
    s.mailbox.message_mut(changed).unwrap().body.text.push_str("A line added here.\n");
    let added = s.mailbox.message(changed).unwrap().body.text.clone();
    for id in &kept[2..] {
        s.load_for_display(*id).unwrap();
    }
    assert_eq!(s.mailbox.message(changed).unwrap().body.text, added);
    let saved = save(&path, &s.mailbox).unwrap();
    assert_eq!(saved.blobs, 1);
    mb.message_mut(changed).unwrap().body.text = added;
    clear_cache();
    let back = whole(&path);
    for id in &kept {
        assert!(back.message(*id).unwrap() == mb.message(*id).unwrap(), "message {id}");
    }
}

/// A session on the mailbox at `path` with none of its bodies in memory.
fn session_without_bodies(path: &Path) -> Session {
    let opened = with_budget(1, || open(path).unwrap());
    let mut s = Session::new(opened.mailbox);
    s.path = Some(path.to_path_buf());
    s
}

/// A source of content that can't be read just now (a file another program holds locked, memory
/// that isn't there for a moment).
struct Unreadable;

impl crate::io::ContentSource for Unreadable {
    fn fetch(&self, _: &Path, _: &ContentRef) -> Result<Arc<Vec<u8>>, String> {
        Err("the file is in use by another program".into())
    }
}

#[test]
fn a_body_that_couldn_t_be_read_for_a_moment_is_still_there_after_a_save_and_a_sweep() {
    let tmp = Temp::new("transient");
    let path = tmp.file();
    let mb = mailbox(24);
    save(&path, &mb).unwrap();
    clear_cache();
    let mut s = session_without_bodies(&path);
    let long = first_with(&mb, |m| m.body.text.len() > INLINE_MAX && m.body.html.is_some());
    let short = first_with(&mb, |m| m.body.text.len() <= INLINE_MAX && m.body.html.is_some());
    s.content_source = Some(Arc::new(Unreadable));
    for id in [long, short] {
        assert!(s.needs_load_for_display(id));
        assert!(s.load_for_display(id).is_err());
        let m = s.mailbox.message(id).unwrap();
        // The view says so, once; a short text kept in the mailbox file is left as it was.
        let text = if id == long { UNAVAILABLE } else { mb.message(id).unwrap().body.text.as_str() };
        assert!(m.body.text == text && !s.needs_load_for_display(id), "message {id}");
    }
    // Saved and swept: the files are still named, and still there.
    s.mailbox.message_mut(long).unwrap().read = true;
    save(&path, &s.mailbox).unwrap();
    assert_eq!(sweep(&path, Duration::ZERO).unwrap().removed, 0);
    for id in [long, short] {
        assert!(blob_file(&path, mb.message(id).unwrap().body.html.as_ref().unwrap().as_bytes()).exists(), "message {id}");
    }
    assert!(blob_file(&path, mb.message(long).unwrap().body.text.as_bytes()).exists());
    // Opened again with the file readable, every body comes back whole.
    clear_cache();
    let mut expect = mb.clone();
    expect.message_mut(long).unwrap().read = true;
    assert!(whole(&path) == expect);
}

#[test]
fn undo_after_a_sweep_brings_back_a_message_whose_content_is_still_there() {
    let tmp = Temp::new("undo-sweep");
    let path = tmp.file();
    let mb = mailbox(24);
    save(&path, &mb).unwrap();
    clear_cache();
    let mut s = session_without_bodies(&path);
    // A message with a long text, HTML and a file, none of it in memory, deleted for good.
    let victim =
        first_with(&mb, |m| m.body.text.len() > INLINE_MAX && m.body.html.is_some() && m.attachments.iter().any(|a| a.data.len() > INLINE_MAX));
    assert!(!s.mailbox.message(victim).unwrap().is_loaded());
    s.run("mail.deletePermanently", &json!({"ids": [victim]})).unwrap();
    save(&path, &s.mailbox).unwrap();
    // The sweep leaves what the Undo step still names.
    sweep(&path, Duration::ZERO).unwrap();
    let was = mb.message(victim).unwrap();
    let files_of = |m: &Message| {
        let mut out = vec![blob_file(&path, m.body.text.as_bytes()), blob_file(&path, m.body.html.as_ref().unwrap().as_bytes())];
        out.extend(m.attachments.iter().filter(|a| a.data.len() > INLINE_MAX).map(|a| blob_file(&path, &a.data)));
        out
    };
    assert!(files_of(was).iter().all(|f| f.exists()));
    // Undone and saved, the mailbox is whole again.
    s.run("edit.undo", &json!({})).unwrap();
    save(&path, &s.mailbox).unwrap();
    clear_cache();
    assert!(whole(&path) == mb);

    // Once nothing in memory names it, the content of a message that is gone is swept.
    s.run("mail.deletePermanently", &json!({"ids": [victim]})).unwrap();
    save(&path, &s.mailbox).unwrap();
    s.forget_history();
    sweep(&path, Duration::ZERO).unwrap();
    assert!(files_of(was).iter().all(|f| !f.exists()));

    // And a message brought back whose content went anyway (taken by hand, say) never stops the
    // mailbox from being saved: it is saved naming it, and says it is unavailable.
    let mut s = session_without_bodies(&path);
    let other = first_with(&s.mailbox, |m| m.body_is_kept() && m.body.text.is_empty());
    let text = blob_file(&path, mb.message(other).unwrap().body.text.as_bytes());
    s.run("mail.deletePermanently", &json!({"ids": [other]})).unwrap();
    save(&path, &s.mailbox).unwrap();
    fs::remove_file(&text).unwrap();
    s.run("edit.undo", &json!({})).unwrap();
    save(&path, &s.mailbox).unwrap();
    s.run("mail.markAllRead", &json!({})).ok();
    save(&path, &s.mailbox).unwrap();
    let back = with_budget(1 << 30, || open(&path).unwrap());
    assert_eq!(back.mailbox.message(other).unwrap().body.text, UNAVAILABLE);
}

/// #702: the order the owner put the accounts in goes into the mailbox file with the save after
/// the move, and comes back from it; the default account stays the first added.
#[test]
fn the_order_of_the_accounts_is_saved_with_the_mailbox() {
    let tmp = Temp::new("account-order");
    let path = tmp.file();
    let mut s = Session::empty();
    let mut add = |email: &str| s.run("account.add", &json!({"email": email})).unwrap()["id"].as_u64().unwrap();
    let (a, b, c) = (add("a@example.org"), add("b@example.org"), add("c@example.org"));
    save(&path, &s.mailbox).unwrap();
    s.run("account.move", &json!({"id": c, "before": b})).unwrap();
    assert!(save(&path, &s.mailbox).unwrap().bytes > 0, "the move is written");
    let back = whole(&path);
    let order: Vec<Id> = back.accounts_in_order().iter().map(|x| x.id).collect();
    assert_eq!(order, [a, c, b]);
    assert_eq!(back.default_account().map(|x| x.id), Some(a));
    assert!(back == s.mailbox);
}

#[test]
fn a_damaged_save_stops_the_reading_there_so_no_later_save_says_mail_is_here_that_isnt() {
    let tmp = Temp::new("damaged-middle");
    let path = tmp.file();
    let mut mb = mailbox(20);
    let inbox = mb.inbox().unwrap();
    mb.folder_mut(inbox).unwrap().uid_seen = 100;
    save(&path, &mb).unwrap();
    let before = mb.clone();
    let at_n = fs::metadata(&path).unwrap().len() as usize;
    // Save N brings new mail: a message, and the Inbox read up to 110.
    let fresh = mb.add_message(Message { folder: inbox, subject: "New mail".into(), ..Default::default() }).unwrap();
    mb.folder_mut(inbox).unwrap().uid_seen = 110;
    assert!(!save(&path, &mb).unwrap().compacted);
    let at_n1 = fs::metadata(&path).unwrap().len() as usize;
    // Save N+1 only makes a folder a favourite: its rest record says 110 too.
    let sent = mb.folders.iter().find(|f| f.id != inbox).unwrap().id;
    mb.folder_mut(sent).unwrap().favorite = true;
    assert!(!save(&path, &mb).unwrap().compacted);
    let good = fs::read(&path).unwrap();

    // One byte of the new message's record in save N changes on the disk.
    let (put_at, _, kind) = records(&good).into_iter().find(|(at, _, _)| *at == at_n).unwrap();
    assert_eq!(kind, 2);
    let bytes = flipped(&good, put_at + 30);
    fs::write(&path, &bytes).unwrap();
    let opened = open(&path).unwrap();
    // The reading stops at save N: the mailbox is as before it, the Inbox read up to 100, so the
    // new mail is fetched again; save N+1 is left out with it, and both are said.
    assert!(loaded(&path, &opened.mailbox) == before, "the mailbox is the one before the damaged save");
    assert!(opened.mailbox.message(fresh).is_none());
    assert_eq!(opened.mailbox.folder(inbox).unwrap().uid_seen, 100);
    assert_eq!((opened.lost_saves, opened.lost_records, opened.unfinished), (2, 0, (bytes.len() - at_n) as u64));
    let notice = opened.notice().unwrap();
    assert!(notice.starts_with("2 saves of the mailbox file were damaged, or came after a damaged one, and were left out"), "{notice}");
    let mut s = crate::Session::empty();
    let said = s.run("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    assert_eq!((said["lostSaves"].as_u64(), said["unfinished"].as_u64()), (Some(2), Some((bytes.len() - at_n) as u64)));
    assert_eq!(said["notice"].as_str(), Some(notice.as_str()));
    // The next save writes the file whole and keeps the damaged one aside, as it was.
    let mut edited = open(&path).unwrap().mailbox;
    let first = *edited.messages.keys().next().unwrap();
    edited.message_mut(first).unwrap().read = true;
    assert!(save(&path, &edited).unwrap().compacted);
    assert_eq!(fs::read(&kept(&path, "damaged-")[0]).unwrap(), bytes);
    let back = open(&path).unwrap();
    assert!(back.notice().is_none() && back.mailbox == edited);
    assert!(at_n1 > at_n);
}

#[test]
fn an_item_left_out_as_damaged_is_told_when_the_mailbox_is_opened_from_the_file_menu() {
    let tmp = Temp::new("damaged-item-told");
    let path = tmp.file();
    save(&path, &mailbox(12)).unwrap();
    let good = fs::read(&path).unwrap();
    let (put_at, _, _) = records(&good).into_iter().filter(|r| r.2 == 2).nth(3).unwrap();
    fs::write(&path, flipped(&good, put_at + 40)).unwrap();
    let mut s = crate::Session::empty();
    assert_eq!(s.run("file.open", &json!({"path": path.to_string_lossy()})).unwrap()["lostRecords"].as_u64(), Some(1));
}
