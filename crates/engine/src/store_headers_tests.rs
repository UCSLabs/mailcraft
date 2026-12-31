// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message's header lines in two parts (HS): what is read by name stays on the message, the
//! rest is its header block, and View Source and what else writes a message have every line, in order.

use super::*;

#[test]
fn what_writes_a_message_whole_writes_every_header_line_kept_beside_the_mailbox_file() {
    let mb = with_exchange_headers(3);
    let tmp = Temp::new("headers-writers");
    let path = tmp.file();
    save(&path, &mb).unwrap();
    clear_cache();
    let (mut s, _) = session_on(&path, &mb, 3);
    let id = *mb.messages.keys().next().unwrap();
    let was = mb.message(id).unwrap();
    assert!(!s.mailbox.message(id).unwrap().header_block.is_loaded(), "kept beside the file");
    let opts = mailcraft_mime_model::WriteOptions::default();
    let expected = mailcraft_mime_model::write(was, &opts);
    // Byte for byte what the message wrote before its block went outside: what a copy put on
    // another server, the Outbox and a forward as attachment are made of.
    assert_eq!(mailcraft_mime_model::write(&s.loaded_message(id).unwrap(), &opts), expected);
    let outbox = s.loaded_outbox(vec![Message::clone(s.mailbox.message(id).unwrap())]);
    assert_eq!(mailcraft_mime_model::write(&outbox[0], &opts), expected);
    // Save Message As (.eml) and Export Folder (.mbox): every line, in its place.
    let eml = s.run("file.exportMessage", &json!({"id": id})).unwrap();
    let eml = crate::cmd::base64_decode(eml["data"].as_str().unwrap()).unwrap();
    let lines = |m: &Message| m.all_headers().iter().map(|(n, v)| format!("{n}: {v}")).collect::<Vec<_>>();
    assert_eq!(lines(&mailcraft_mime_model::parse(&eml)), lines(&mailcraft_mime_model::parse(&expected)));
    let mbox = s.run("file.exportFolder", &json!({"id": was.folder})).unwrap();
    let all = mailcraft_mime_model::parse_mbox(&crate::cmd::base64_decode(mbox["data"].as_str().unwrap()).unwrap());
    assert!(all.iter().any(|m| m.message_id == was.message_id && lines(m) == lines(&mailcraft_mime_model::parse(&expected))));
    // Save As (one file): every line, in the shape every MailCraft reads.
    let whole = s.loaded_mailbox().unwrap();
    assert_eq!(whole.message(id).unwrap().all_headers(), was.all_headers());
    let single = crate::io::write_mailbox(&whole).unwrap();
    assert!(String::from_utf8_lossy(&single).contains("X-MS-Exchange-AntiSpam-MessageData-0"));
    let copy = tmp.0.join("copy.mailcraft");
    s.run("file.saveAs", &json!({"path": copy})).unwrap();
    let exported: Value = serde_json::from_slice(&fs::read(&copy).unwrap()).unwrap();
    assert_eq!(exported, serde_json::from_slice::<Value>(&single).unwrap());
    assert!(!s.mailbox.message(id).unwrap().header_block.is_loaded(), "Save As leaves the source content on disk");
    // View Source: every line, in its place.
    let source = s.run("mail.viewSource", &json!({"id": id})).unwrap();
    let source = source["source"].as_str().unwrap();
    let mut at = 0;
    for (name, value) in was.all_headers() {
        let line = format!("{name}: {value}\n");
        let found = source.get(at..).and_then(|rest| rest.find(&line)).unwrap_or_else(|| panic!("{line} in {source}"));
        at += found + line.len();
    }
    // Its block gone from the disk: what reads it says so in the log, and writes the rest.
    packs(&path).into_iter().for_each(|f| fs::remove_file(f).unwrap());
    clear_cache();
    let without = s.loaded_message(id).unwrap();
    assert_eq!(without.all_headers(), was.headers);
    assert!(s.run("mail.viewSource", &json!({"id": id})).unwrap()["source"].as_str().unwrap().contains("List-Id: <news.example.org>"));
}

/// A message split by a version before this one (#2059) is written out as an Internet message
/// (Save Message As, Export Folder, a copy put on a server) without the verdicts and Exchange's
/// stamps on it: its block may be one lost with the server's hop in it (unreadable, read as
/// none, or split again without it), and the copy, read back as fresh mail, would be believed by
/// where its verdict stands among the hops left. The mailbox, and a mailbox file saved of it,
/// keep them; mail split by this version keeps its hops on it, and its verdicts with them
/// (`what_writes_a_message_whole_writes_every_header_line_kept_beside_the_mailbox_file`).
#[test]
fn a_message_split_before_is_written_out_without_its_verdicts() {
    let mut mb = with_exchange_headers(2);
    let ids: Vec<Id> = mb.messages.keys().copied().collect();
    for id in &ids {
        let mut m = Message::clone(mb.message(*id).unwrap());
        m.hops_kept = false;
        mb.messages.insert(*id, Arc::new(m));
    }
    let tmp = Temp::new("headers-split-before");
    let path = tmp.file();
    save(&path, &mb).unwrap();
    clear_cache();
    let (mut s, _) = session_on(&path, &mb, 2);
    let id = ids[0];
    assert!(!s.mailbox.message(id).unwrap().header_block.is_loaded() && !s.mailbox.message(id).unwrap().hops_kept);
    let trust = |m: &Message| {
        m.all_headers()
            .into_iter()
            .filter(|(name, _)| {
                ["Authentication-Results", "ARC-Authentication-Results", mailcraft_model::auth_results::AUTH_AS].contains(&name.as_str())
            })
            .count()
    };
    let had = trust(mb.message(id).unwrap());
    assert!(had > 0);
    let written = |s: &mut Session| {
        let eml = s.run("file.exportMessage", &json!({"id": id})).unwrap();
        let eml = mailcraft_mime_model::parse(&crate::cmd::base64_decode(eml["data"].as_str().unwrap()).unwrap());
        let folder = s.mailbox.message(id).unwrap().folder;
        let mbox = s.run("file.exportFolder", &json!({"id": folder})).unwrap();
        let mbox = mailcraft_mime_model::parse_mbox(&crate::cmd::base64_decode(mbox["data"].as_str().unwrap()).unwrap());
        let placed = s.placeable(s.mailbox.message(id).unwrap()).unwrap().unwrap();
        [eml, mbox.into_iter().find(|m| m.message_id == s.mailbox.message(id).unwrap().message_id).unwrap(), Message::clone(&placed)]
    };
    // With its block read whole, and with its block gone from the disk.
    for lost in [false, true] {
        if lost {
            packs(&path).into_iter().for_each(|f| fs::remove_file(f).unwrap());
            clear_cache();
        }
        for m in written(&mut s) {
            assert_eq!(trust(&m), 0, "lost {lost}: {:?}", m.all_headers());
            assert!(m.has_header("List-Id"), "the rest is written");
        }
    }
    // Left as they are on the message here, and in a mailbox file saved of it.
    assert_eq!(trust(s.mailbox.message(id).unwrap()), had);
    assert_eq!(trust(s.loaded_mailbox().unwrap().message(id).unwrap()), had);
}

/// Run Rules Now with a rule that looks for words in the header finds them in the lines kept
/// beside the mailbox file, which it brings in for the rule and lets go of again; with those
/// lines gone from the disk, the rule can't tell and leaves the mail alone (#566).
#[test]
fn run_rules_now_reads_the_header_lines_kept_beside_the_mailbox_file() {
    use mailcraft_model::{Action, Condition, Rule};
    let mut mb = with_exchange_headers(3);
    let account = mb.accounts[0].id;
    let inbox = mb.inbox().unwrap();
    let reports = mb.add_folder(account, None, "Reports").unwrap();
    let ids: Vec<Id> = mb.messages.keys().copied().collect();
    for id in &ids {
        // As a message read from its bytes keeps the lines it reads into itself.
        mb.message_mut(*id).unwrap().read_header = "From: Ada Aldrin <ada@example.org>\n".into();
    }
    let header = Condition::HeaderContains(vec!["x-ms-exchange-antispam-messagedata-0".into()]);
    let rule =
        Rule { id: 1, name: "Reports".into(), enabled: true, conditions: vec![header], actions: vec![Action::MoveTo(reports)], ..Default::default() };
    mb.rules.push(rule);
    let tmp = Temp::new("headers-rules");
    let path = tmp.file();
    save(&path, &mb).unwrap();
    clear_cache();

    // The lines gone from the disk: nothing moves.
    let (mut s, _) = session_on(&path, &mb, 3);
    assert!(ids.iter().all(|id| !s.mailbox.message(*id).unwrap().header_block.is_loaded()), "kept beside the file");
    let saved = packs(&path).into_iter().map(|f| (f.clone(), fs::read(&f).unwrap())).collect::<Vec<_>>();
    saved.iter().for_each(|(f, _)| fs::remove_file(f).unwrap());
    clear_cache();
    assert_eq!(s.run("rules.run", &json!({"folder": inbox})).unwrap()["matched"], json!(0));
    assert!(ids.iter().all(|id| s.mailbox.message(*id).unwrap().folder == inbox));

    // There: every message is moved, and its block is let go of again.
    saved.iter().for_each(|(f, bytes)| fs::write(f, bytes).unwrap());
    clear_cache();
    assert_eq!(s.run("rules.run", &json!({"folder": inbox})).unwrap()["matched"], json!(3));
    for id in &ids {
        let m = s.mailbox.message(*id).unwrap();
        assert_eq!(m.folder, reports);
        assert!(!m.header_block.is_loaded(), "the block of message {id} stays beside the file");
    }
    // A word in no line: each message is brought in, read and put back as it was.
    let (mut s, _) = session_on(&path, &mb, 3);
    s.mailbox.rules[0].conditions = vec![Condition::HeaderContains(vec!["no-such-line".into()])];
    let before: Vec<Arc<Message>> = ids.iter().map(|id| s.mailbox.messages.get(id).unwrap().clone()).collect();
    assert_eq!(s.run("rules.run", &json!({"folder": inbox})).unwrap()["matched"], json!(0));
    assert!(ids.iter().zip(&before).all(|(id, was)| Arc::ptr_eq(s.mailbox.messages.get(id).unwrap(), was)), "the mail as it was");
}

/// Run Rules Now brings in the header block for "except if it is an automatic reply" too: a block
/// kept as a build from before the mark stayed on the message kept it, with the mark among its
/// lines, leaves the reply alone, the block there or gone (#566).
#[test]
fn run_rules_now_reads_an_automatic_reply_mark_kept_beside_the_mailbox_file() {
    use mailcraft_model::{Action, Condition, HeaderBlock, HeaderLine, Rule};
    let mut mb = with_exchange_headers(2);
    let account = mb.accounts[0].id;
    let inbox = mb.inbox().unwrap();
    let reports = mb.add_folder(account, None, "Reports").unwrap();
    let ids: Vec<Id> = mb.messages.keys().copied().collect();
    // The first is an automatic reply, the other isn't.
    for id in &ids[..1] {
        let m = mb.message_mut(*id).unwrap();
        let mut lines = m.header_block.lines();
        let at = lines.len() + m.headers.len();
        lines.push(HeaderLine { at, name: "Auto-Submitted".into(), value: "auto-replied".into() });
        m.header_block = HeaderBlock::of(&lines);
    }
    let subject = Condition::SubjectContains(vec!["message".into()]);
    mb.rules.push(Rule {
        id: 1,
        name: "Reports".into(),
        enabled: true,
        conditions: vec![subject],
        exceptions: vec![Condition::AutomaticReply],
        actions: vec![Action::MoveTo(reports)],
        ..Default::default()
    });
    let tmp = Temp::new("headers-rules-auto");
    let path = tmp.file();
    save(&path, &mb).unwrap();
    clear_cache();
    let (mut s, _) = session_on(&path, &mb, 2);
    assert!(ids.iter().all(|id| !s.mailbox.message(*id).unwrap().header_block.is_loaded()), "kept beside the file");
    assert_eq!(s.run("rules.run", &json!({"folder": inbox})).unwrap()["matched"], json!(1), "the one that isn't a reply");
    let folder = |s: &Session, id: Id| s.mailbox.message(id).unwrap().folder;
    assert_eq!((folder(&s, ids[0]), folder(&s, ids[1])), (inbox, reports));
    packs(&path).into_iter().for_each(|f| fs::remove_file(f).unwrap());
    clear_cache();
    assert_eq!(s.run("rules.run", &json!({"folder": inbox})).unwrap()["matched"], json!(0), "can't be told");
    assert_eq!(folder(&s, ids[0]), inbox);
}

/// A mailbox with one message split as a version that didn't read `List-Unsubscribe` by name
/// split it: the line is in the block (#1751). Its id and every header line, in order.
fn split_by_an_earlier_version() -> (Mailbox, Id, Vec<(String, String)>) {
    let mut mb = with_exchange_headers(2);
    let id = *mb.messages.keys().next().unwrap();
    let mut all = exchange_headers(0);
    all.insert(6, ("List-Unsubscribe".into(), "<mailto:leave@example.org>".into()));
    let old_working = |name: &str| !name.eq_ignore_ascii_case("List-Unsubscribe") && mailcraft_model::headers::is_working_name(name);
    let mut m = Message::clone(mb.message(id).unwrap());
    m.headers = all.iter().filter(|(name, _)| old_working(name)).cloned().collect();
    let lines: Vec<mailcraft_model::HeaderLine> = all
        .iter()
        .enumerate()
        .filter(|(_, (name, _))| !old_working(name))
        .map(|(at, (name, value))| mailcraft_model::HeaderLine { at, name: name.clone(), value: value.clone() })
        .collect();
    m.header_block = mailcraft_model::HeaderBlock::of(&lines);
    m.read = true;
    mb.messages.insert(id, Arc::new(m));
    (mb, id, all)
}

#[test]
fn a_message_split_by_an_earlier_version_gets_the_lines_now_read_by_name_when_shown() {
    // Kept beside the mailbox file.
    let (mb, id, all) = split_by_an_earlier_version();
    let tmp = Temp::new("headers-lifted");
    let path = tmp.file();
    save(&path, &mb).unwrap();
    clear_cache();
    let (mut s, _) = session_on(&path, &mb, 2);
    assert!(!s.mailbox.message(id).unwrap().header_block.is_loaded(), "kept beside the file");
    assert!(s.mailbox.message(id).unwrap().header("List-Unsubscribe").is_none(), "not found before it is shown");
    let rows = s.rows();
    assert!(rows.iter().any(|row| row.members.contains(&id)));
    let counts = s.folder_counts();
    let conversation = s.conversation(id);
    assert!(!s.prepare_conversations());
    // Shown in the reading pane, though read already: the line is read by name from then on,
    // every line still in its place, and nothing else of the message changes.
    s.run("mail.select", &json!({"id": id})).unwrap();
    let m = s.mailbox.message(id).unwrap();
    assert_eq!(m.header("List-Unsubscribe"), Some("<mailto:leave@example.org>"));
    assert!(m.read);
    assert_eq!(s.loaded_message(id).unwrap().all_headers(), all);
    assert!(Arc::ptr_eq(&s.rows(), &rows), "the same list");
    assert!(Arc::ptr_eq(&s.folder_counts(), &counts), "the same folder counts");
    assert!(!s.prepare_conversations(), "the thread index is still current");
    assert!(Arc::ptr_eq(&s.conversation(id), &conversation), "the same conversation");
    // Saved so, and found again after the mailbox is opened again.
    save(&path, &s.mailbox).unwrap();
    clear_cache();
    let back = whole(&path);
    assert_eq!(back.message(id).unwrap().header("List-Unsubscribe"), Some("<mailto:leave@example.org>"));
    assert_eq!(back.message(id).unwrap().all_headers(), all);
    // Looked at once a session: shown again, nothing is read or changed.
    let rev = s.rev();
    s.run("mail.select", &json!({"id": id})).unwrap();
    assert_eq!(s.rev(), rev);
}

#[test]
fn a_lifted_header_that_changes_the_list_size_still_rebuilds_the_list() {
    let (mut mb, id, _) = split_by_an_earlier_version();
    let m = mb.message_mut(id).unwrap();
    let mut lines = m.header_block.lines();
    lines.push(mailcraft_model::HeaderLine { at: lines.len() + m.headers.len(), name: mailcraft_model::NOT_DOWNLOADED.into(), value: "1".into() });
    m.header_block = mailcraft_model::HeaderBlock::of(&lines);
    assert!(m.list_size().is_some());
    let mut s = Session::new(mb);
    let rows = s.rows();
    let counts = s.folder_counts();
    s.run("mail.select", &json!({"id": id})).unwrap();
    assert_eq!(s.mailbox.message(id).unwrap().list_size(), None);
    assert!(!Arc::ptr_eq(&s.rows(), &rows), "the list's inputs changed");
    assert!(Arc::ptr_eq(&s.folder_counts(), &counts), "the counts still stand");
}

#[test]
fn a_message_shown_in_one_mailbox_gets_its_lines_in_the_next_one_opened() {
    // The same message, so the same id, in two files: shown in the first, then the second is
    // opened in the same session (File › Open) and the message shown there too.
    let (mb, id, _) = split_by_an_earlier_version();
    let (first, second) = (Temp::new("headers-lifted-1"), Temp::new("headers-lifted-2"));
    save(&first.file(), &mb).unwrap();
    save(&second.file(), &mb).unwrap();
    clear_cache();
    let (mut s, _) = session_on(&first.file(), &mb, 2);
    s.run("mail.select", &json!({"id": id})).unwrap();
    assert_eq!(s.mailbox.message(id).unwrap().header("List-Unsubscribe"), Some("<mailto:leave@example.org>"));
    let (_, opened) = session_on(&second.file(), &mb, 2);
    s.replace_mailbox(opened.mailbox, None);
    s.path = Some(second.file());
    assert!(s.mailbox.message(id).unwrap().header("List-Unsubscribe").is_none(), "not found before it is shown");
    s.run("mail.select", &json!({"id": id})).unwrap();
    assert_eq!(s.mailbox.message(id).unwrap().header("List-Unsubscribe"), Some("<mailto:leave@example.org>"));
}

/// A step taken before the message was first shown holds it from before its lines were lifted:
/// Undo puts it back so, and it gets them again when it is shown again.
#[test]
fn a_message_undo_puts_back_from_before_its_lines_were_lifted_gets_them_when_shown_again() {
    let (mb, id, _) = split_by_an_earlier_version();
    let mut s = Session::new(mb);
    s.run("mail.toggleFlag", &json!({"ids": [id]})).unwrap();
    s.run("mail.select", &json!({"id": id})).unwrap();
    assert_eq!(s.mailbox.message(id).unwrap().header("List-Unsubscribe"), Some("<mailto:leave@example.org>"));
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.message(id).unwrap().header("List-Unsubscribe").is_none(), "put back as the step holds it");
    s.run("mail.select", &json!({"id": id})).unwrap();
    assert_eq!(s.mailbox.message(id).unwrap().header("List-Unsubscribe"), Some("<mailto:leave@example.org>"));
}

/// A search of every folder lists two unread messages, and a Move takes both to another folder,
/// where the search still lists them (#2004). The selection falls on the second, whose lines are
/// lifted once it is shown: its block as it was before is named by the Move's step alone once the
/// mailbox is saved. Its read mark goes into that step too, made at once or once File › Options'
/// seconds are up: the step then holds another copy of it. Mail that came and went since leaves
/// the pack mostly unnamed, and the next save writes it whole, into a fresh pack: the block the
/// step holds goes along, and Undo puts the message back with every line.
#[test]
fn a_read_mark_put_into_a_step_keeps_its_header_block_through_a_fresh_pack() {
    // Small, so that a small mailbox gets there.
    TEST_PACK_SLACK.set(16 << 10);
    for delay in [0, 10] {
        let (mut mb, second, all) = split_by_an_earlier_version();
        let first = *mb.messages.keys().find(|id| **id != second).unwrap();
        let account = mb.accounts[0].id;
        let inbox = mb.inbox().unwrap();
        let projects = mb.add_folder(account, None, "Projects").unwrap();
        for (id, subject) in [(first, "Zebrafish tank one"), (second, "Zebrafish tank two")] {
            let m = mb.message_mut(id).unwrap();
            (m.subject, m.read) = (subject.into(), false);
        }
        let tmp = Temp::new(&format!("headers-read-into-step-{delay}"));
        let path = tmp.file();
        save(&path, &mb).unwrap();
        clear_cache();
        let (mut s, opened) = session_on(&path, &mb, 2);
        drop(opened);
        s.run("folder.select", &json!({"id": inbox})).unwrap();
        s.run("view.search", &json!({"query": "zebrafish", "scope": "everywhere"})).unwrap();
        assert_eq!(s.rows().iter().map(|r| r.id).collect::<Vec<_>>(), [first, second], "{delay} s");
        s.run("file.options", &json!({"readDelay": delay})).unwrap();
        s.run("mail.select", &json!({"id": first})).unwrap();
        s.run("mail.move", &json!({"ids": [first, second], "folder": projects})).unwrap();
        assert_eq!(s.sel.messages, [second], "{delay} s");
        assert_eq!(s.mailbox.message(second).unwrap().header("List-Unsubscribe"), Some("<mailto:leave@example.org>"), "{delay} s: lifted");
        if delay > 0 {
            assert_eq!(s.run("mail.markShownRead", &json!({})).unwrap(), json!({"marked": true}), "{delay} s");
        }
        assert!(s.mailbox.message(second).unwrap().read, "{delay} s");
        save(&path, &s.mailbox).unwrap();
        // Mail that comes, is saved, and goes again (taken away on its server): no step holds it.
        let came: Vec<Id> = (100..112)
            .map(|n| {
                let mut m = Message { folder: inbox, subject: format!("Passing {n}"), ..Default::default() };
                (m.headers, m.header_block) = mailcraft_model::headers::split(exchange_headers(n));
                s.mailbox.add_message(m).unwrap()
            })
            .collect();
        s.mailbox_changed();
        save(&path, &s.mailbox).unwrap();
        for id in &came {
            s.mailbox.messages.remove(id);
        }
        s.mailbox_changed();
        assert!(save(&path, &s.mailbox).unwrap().compacted, "{delay} s: written whole");
        assert_eq!(packs(&path).len(), 1, "{delay} s: into a fresh pack, the old one gone");
        clear_cache();
        s.run("edit.undo", &json!({})).unwrap();
        let m = s.mailbox.message(second).unwrap();
        assert_eq!((m.folder, m.read), (inbox, true), "{delay} s: back, and read");
        assert_eq!(s.loaded_message(second).unwrap().all_headers(), all, "{delay} s: every line, from the block the step holds");
    }
}
