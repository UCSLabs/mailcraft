// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A copy of a session made to read ([`Session::reader`]) answers what the session itself would,
//! and leaves it as it was.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use mailcraft_model::{Address, Body, FolderKind, Id, Mailbox, Message};
use serde_json::{Value, json};

use crate::{Bodies, Session};

const MESSAGES: usize = 12;

/// A folder of its own under the system's temporary folder, removed afterwards.
struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        static N: AtomicU64 = AtomicU64::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("mailcraft-reader-{}-{n}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A mailbox saved at `path`, with an Inbox of messages whose texts are long enough to be kept
/// outside the mailbox file.
fn saved(tmp: &Temp) -> PathBuf {
    let path = tmp.0.join("mailbox.mailcraft");
    let mut mb = Mailbox::with_local_account("Avery", "avery@mail.example");
    let account = mb.accounts[0].id;
    let folder = mb.folders.iter().find(|f| f.kind == FolderKind::Inbox).unwrap().id;
    let filler = " Nothing else of note this week, all is well with the project.".repeat(30);
    for i in 0..MESSAGES {
        let word = if i % 3 == 0 { "zymurgy" } else { "quokka" };
        let (name, email) = if i % 2 == 0 { ("Ada", "ada@example.org") } else { ("Kit", "kit@example.org") };
        let m = Message {
            folder,
            account,
            date: 1_790_000_000 + i as i64,
            subject: format!("Week {i}"),
            from: Address::new(name, email),
            body: Body { text: format!("About the {word} trip.{filler}"), html: None },
            ..Default::default()
        };
        mb.add_message(m).unwrap();
    }
    crate::store::save(&path, &mb).unwrap();
    path
}

/// A session on the mailbox at `path`, with no body in memory.
fn session(path: &Path, index: bool) -> Session {
    let opened = crate::store::with_budget(1, || crate::store::open(path)).unwrap();
    let mut s = Session::new(opened.mailbox);
    s.path = Some(path.to_path_buf());
    s.index_words = index;
    s.search_time = Duration::from_secs(600);
    let _ = s.rows();
    if index {
        s.wait_for_word_index();
        // (A list made before the index was ready is made once more.)
        let _ = s.rows();
    }
    s
}

fn asked() -> Vec<Value> {
    let queries = ["", "from:ada", "from:ada@example.org", "zymurgy", "quokka trip", "\"zymurgy trip\"", "\"trip zymurgy\"", "-zymurgy", "nothing"];
    let mut out: Vec<Value> = queries.iter().map(|q| json!({"folder": "inbox", "query": q})).collect();
    out.extend([json!({}), json!({"limit": 3}), json!({"query": "zymurgy", "limit": 1}), json!({"folder": "no such"}), json!({"account": 1})]);
    out
}

fn read(s: &mut Session, params: &Value) -> Result<Value, String> {
    s.reader(params).run("mail.list", params).map_err(|e| e.to_string())
}

#[test]
fn it_answers_what_the_session_does() {
    for index in [false, true] {
        let tmp = Temp::new("reader-same");
        let path = saved(&tmp);
        for agent in [false, true] {
            for params in asked() {
                let mut s = session(&path, index);
                let mut reader = s.reader(&params);
                if agent {
                    reader.for_agent(Vec::new());
                    s.agent = Some(Vec::new());
                }
                let theirs = reader.run("mail.list", &params).map_err(|e| e.to_string());
                let ours = s.run("mail.list", &params).map_err(|e| e.to_string());
                assert_eq!(theirs, ours, "{params}, index: {index}, agent: {agent}");
            }
        }
    }
}

/// The sample mailbox, with a message whose text is a long one.
fn sample() -> (Session, Id) {
    let now = 1_791_993_600;
    let mut s = Session::at(crate::sample::mailbox(now, 0), now, 0);
    let mut m = s.mailbox.messages.values().find(|m| !m.draft && !m.has_original()).map(|m| (**m).clone()).unwrap();
    (m.id, m.message_id) = (0, "<long@example.org>".into());
    m.body.text = "A line of the long report, as agreed.\n".repeat(40_000);
    let long = s.mailbox.add_message(m).unwrap();
    // (A contact with a picture: an agent's cards are without them.)
    let contact = *s.mailbox.contacts.keys().next().unwrap();
    s.mailbox.contact_mut(contact).unwrap().picture = mailcraft_model::ContactPicture::new(b"GIF89a....".to_vec());
    s.mailbox_changed();
    (s, long)
}

/// Every other command that is read apart answers as the session does too.
#[test]
fn the_other_commands_answer_what_the_session_does() {
    let (s, long) = sample();
    let short = s.mailbox.messages.values().find(|m| m.id != long && !m.draft).unwrap().id;
    let account = s.mailbox.default_account().unwrap().id;
    let asked = [
        ("mail.get", json!({"id": long})),
        ("mail.get", json!({"id": short})),
        ("mail.get", json!({"id": 987_654_321})),
        ("mail.get", json!({"id": long, "index": 0})),
        ("compose.suggest", json!({"query": "a", "limit": 20})),
        ("compose.suggest", json!({})),
        ("folder.properties", json!({})),
        ("folder.properties", json!({"account": account})),
        ("file.exportFolder", json!({})),
        ("file.exportContacts", json!({})),
        ("file.print", json!({"id": long})),
        ("file.print", json!({"what": "calendar"})),
        ("file.saveAsPdf", json!({"ids": [short]})),
        ("file.saveAsPdf", json!({"what": "contacts"})),
    ];
    for id in crate::IN_BACKGROUND {
        assert!(*id == "mail.list" || asked.iter().any(|(x, _)| x == id), "{id} is tried here too");
    }
    for (id, params) in asked {
        for agent in [false, true] {
            let mut s = Session::at(s.mailbox.clone(), s.now(), 0);
            s.print_fallbacks = Some(Vec::new());
            s.sel.messages = vec![short];
            let mut reader = s.reader(&params);
            if agent {
                reader.for_agent(Vec::new());
                s.agent = Some(Vec::new());
            }
            let theirs = reader.run(id, &params).map_err(|e| e.to_string());
            let ours = s.run(id, &params).map_err(|e| e.to_string());
            assert!(theirs == ours, "{id} {params}, agent: {agent}: {:.200?} but {:.200?}", theirs, ours);
        }
    }
}

/// A reader writes no file: what a command would write comes back with what it answers.
#[test]
fn it_writes_no_file_itself() {
    let tmp = Temp::new("reader-files");
    let (mut s, long) = sample();
    s.print_fallbacks = Some(Vec::new());
    let folder = s.view.folder;
    let asked = [
        ("file.print", json!({"id": long})),
        ("file.saveAsPdf", json!({"id": long})),
        ("file.exportContacts", json!({})),
        ("file.exportFolder", json!({"id": folder})),
    ];
    for (id, mut params) in asked {
        let path = tmp.0.join(format!("{id}.file"));
        params["path"] = json!(path.to_string_lossy());
        let mut reader = s.reader(&params);
        let answer = reader.run(id, &params).unwrap();
        assert!(!path.exists(), "{id}");
        assert_eq!(answer["path"], params["path"], "{id}");
        for file in reader.finish().files {
            file.write().unwrap();
        }
        assert_eq!(answer["bytes"], std::fs::metadata(&path).unwrap().len(), "{id}");
    }
}

/// What `s` answers `id` with `params`, read apart, and what that was made from.
fn made_from(s: &mut Session, id: &str, params: Value) -> (Value, crate::ReadFrom) {
    let params = s.naming_selected(id, params);
    let mut reader = s.reader(&params);
    let answer = reader.run(id, &params).unwrap();
    let from = reader.finish().read_from;
    assert!(from.all_in(&s.mailbox), "{id}: nothing has gone yet");
    (answer, from)
}

/// The answer to a client that sent no params at all doesn't stand once the message it is of,
/// the selected one, has gone.
#[test]
fn an_answer_of_the_selected_message_goes_with_it() {
    let (mut s, long) = sample();
    s.sel.messages = vec![long];
    let (answer, from) = made_from(&mut s, "mail.get", Value::Null);
    assert_eq!(answer["id"], long);
    s.mailbox.remove_message(long).unwrap();
    assert!(!from.all_in(&s.mailbox));
}

/// A list names more messages than those its rows are of.
#[test]
fn a_list_was_made_from_every_message_it_names() {
    let rows = json!([{"id": 1, "conversation": [1, 2], "elsewhere": [3]}, {"id": 4, "collapsed": [4, 5]}, {"id": 6, "under": 7}]);
    let mut named = crate::session::listed(&json!({"messages": rows}));
    named.sort_unstable();
    named.dedup();
    assert_eq!(named, [1, 2, 3, 4, 5, 6, 7]);
}

/// Somebody suggested as a contact, or for their mail alone, is suggested no more without it.
#[test]
fn a_suggestion_goes_with_what_it_is_known_from() {
    let (mut s, long) = sample();
    let emails = vec![mailcraft_model::Labeled::new("Work", "zeno.quill@example.org")];
    let zeno = mailcraft_model::Contact { display_name: "Zeno Quill".into(), emails, ..Default::default() };
    let contact = s.mailbox.add_contact(zeno);
    let mut m = (**s.mailbox.messages.get(&long).unwrap()).clone();
    (m.id, m.message_id) = (0, "<zelda@example.org>".into());
    m.from = Address::new("Zelda Marsh", "Zelda.Marsh@example.org");
    let mail = s.mailbox.add_message(m).unwrap();
    s.mailbox_changed();

    let (answer, from) = made_from(&mut s, "compose.suggest", json!({"query": "zeno"}));
    assert_eq!(answer["suggestions"][0]["email"], "zeno.quill@example.org");
    s.mailbox.remove_contact(contact).unwrap();
    assert!(!from.all_in(&s.mailbox), "the contact");

    let (answer, from) = made_from(&mut s, "compose.suggest", json!({"query": "zelda"}));
    assert!(answer["suggestions"][0]["email"].as_str().unwrap().eq_ignore_ascii_case("zelda.marsh@example.org"));
    s.mailbox.remove_message(mail).unwrap();
    assert!(!from.all_in(&s.mailbox), "the message");
}

/// One address written with capitals and without, letters outside ASCII too, is one person's, whose
/// name may come from either message.
#[test]
fn a_suggestion_goes_with_mail_that_writes_the_address_otherwise() {
    let (mut s, long) = sample();
    let mut add = |id: &str, name: &str, email: &str, later: i64| {
        let mut m = (**s.mailbox.messages.get(&long).unwrap()).clone();
        (m.id, m.message_id) = (0, id.into());
        m.from = Address::new(name, email);
        m.date += later;
        s.mailbox.add_message(m).unwrap()
    };
    add("<one@example.org>", "First Marsh", "\u{c9}va@example.org", 0);
    let newer = add("<two@example.org>", "Zelda Marsh", "\u{e9}va@example.org", 60);
    s.mailbox_changed();
    let (answer, from) = made_from(&mut s, "compose.suggest", json!({"query": "zelda"}));
    assert_eq!(answer["suggestions"][0]["name"], "Zelda Marsh", "{answer}");
    s.mailbox.remove_message(newer).unwrap();
    assert!(!from.all_in(&s.mailbox));
}

/// A message is worth a copy of the session for a long text alone, and only when nothing of it
/// is known to the session itself.
#[test]
fn only_a_long_message_is_read_apart() {
    let (mut s, long) = sample();
    let short = s.mailbox.messages.values().find(|m| m.id != long).unwrap().id;
    assert!(s.reads_in_background("mail.get", &json!({"id": long})));
    assert!(!s.reads_in_background("mail.get", &json!({"id": short})));
    assert!(!s.reads_in_background("mail.get", &json!({"id": 987_654_321})) && !s.reads_in_background("mail.get", &json!({"id": "x"})));
    s.sel.messages = vec![long];
    assert!(s.reads_in_background("mail.get", &json!({})), "the selected one");
    s.mailbox.message_mut(long).unwrap().original = mailcraft_model::Original::new(b"signed".to_vec());
    assert!(!s.reads_in_background("mail.get", &json!({"id": long})), "its signature is checked by the session");
    assert!(s.reads_in_background("mail.list", &json!({})) && !s.reads_in_background("mail.flag", &json!({"id": long})));
}

/// The copy holds the mailbox only until it is done with, and a change made while it is there
/// copies what it touches alone.
#[test]
fn a_change_meanwhile_leaves_the_rest_shared() {
    let (mut s, long) = sample();
    let account = s.mailbox.default_account().unwrap().id;
    let folder = s.mailbox.messages.get(&long).unwrap().folder;
    for i in 0..4_000 {
        s.mailbox.add_message(Message { folder, account, date: 1_790_000_000 + i, ..Default::default() }).unwrap();
    }
    s.mailbox_changed();
    let params = json!({"folder": folder, "query": "report"});
    let reader = s.reader(&params);
    let there = Arc::downgrade(s.mailbox.messages.get(&long).unwrap());
    s.run("mail.flag", &json!({"id": long})).unwrap();
    s.history.clear();
    let copy = reader.session.mailbox.messages.clone();
    let own = s.mailbox.messages.chunks().iter().zip(copy.chunks()).filter(|(a, b)| !Arc::ptr_eq(a.1, b.1)).count();
    assert_eq!(own, 1, "one chunk of {} is the session's own now", s.mailbox.messages.chunks().len());
    drop(copy);
    assert!(there.upgrade().is_some(), "the copy still has the message as it was");
    let mut reader = reader;
    reader.run("mail.list", &params).unwrap();
    let finished = reader.finish();
    assert!(there.upgrade().is_none(), "nothing holds the mailbox once it is done with");
    s.take_from_reader(finished.found);
}

/// Who the owner wrote to is counted once, wherever it was counted.
#[test]
fn what_it_counted_is_there_for_the_session() {
    let (mut s, long) = sample();
    let params = json!({"query": "a"});
    let mut reader = s.reader(&params);
    reader.run("compose.suggest", &params).unwrap();
    s.take_from_reader(reader.finish().found);
    assert!(s.send_counts.lock().unwrap().is_some());
    // Not for a mailbox that has changed since.
    s.run("mail.flag", &json!({"id": long})).unwrap();
    *s.send_counts.lock().unwrap() = None;
    let mut reader = s.reader(&params);
    reader.run("compose.suggest", &params).unwrap();
    s.run("mail.clearFlag", &json!({"id": long})).unwrap();
    s.take_from_reader(reader.finish().found);
    assert!(s.send_counts.lock().unwrap().is_none());
}

/// What a search doesn't get to in its time is said by both alike.
#[test]
fn it_says_what_it_left_unsearched() {
    let tmp = Temp::new("reader-unsearched");
    let path = saved(&tmp);
    let mut s = session(&path, false);
    s.search_time = Duration::ZERO;
    let params = json!({"folder": "inbox", "query": "zymurgy"});
    let theirs = read(&mut s, &params).unwrap();
    assert_eq!(theirs["unsearched"], MESSAGES);
    assert_eq!(Ok(theirs), s.run("mail.list", &params).map_err(|e| e.to_string()));
}

#[test]
fn it_leaves_the_session_as_it_was() {
    let tmp = Temp::new("reader-leaves");
    let path = saved(&tmp);
    for index in [false, true] {
        let mut s = session(&path, index);
        let (mailbox, view, builds, loads, rev) = (s.mailbox.clone(), s.view.clone(), s.list_builds(), s.loads(), s.rev());
        for params in asked() {
            let _ = read(&mut s, &params);
        }
        let _ = s.rows();
        assert_eq!((s.list_builds(), s.loads(), s.rev(), s.dirty), (builds, loads, rev, false), "the list in view was built again, index: {index}");
        assert!(s.mailbox == mailbox && serde_json::to_value(&s.view).unwrap() == serde_json::to_value(&view).unwrap());
    }
}

/// A message changed or taken away after the copy was made is searched as the copy has it,
/// whatever the session's word index has come to hold meanwhile.
#[test]
fn it_searches_its_own_messages_whatever_the_index_holds_by_then() {
    let tmp = Temp::new("reader-index");
    let path = saved(&tmp);
    let mut s = session(&path, true);
    let ids: Vec<Id> = s.mailbox.messages.values().map(|m| m.id).collect();
    let params = json!({"query": "subject:week"});
    let mut reader = s.reader(&params);
    s.run("mail.deletePermanently", &json!({"id": ids[0]})).unwrap();
    s.mailbox.message_mut(ids[1]).unwrap().subject = "Another matter".into();
    s.mailbox_changed();
    s.wait_for_word_index();
    s.view.search = "subject:week".into();
    assert_eq!(s.rows().len(), MESSAGES - 2, "the session's own index has both changes");
    assert_eq!(reader.run("mail.list", &params).unwrap()["total"], MESSAGES);
}

/// A folder with more messages than are asked of the index at a time, some of them changed since the
/// copy was made.
#[test]
fn it_searches_a_large_folder_as_the_session_does() {
    let tmp = Temp::new("reader-large");
    let path = saved(&tmp);
    let mut s = session(&path, true);
    let account = s.mailbox.accounts[0].id;
    let folder = s.view.folder;
    let ids: Vec<Id> = (0..5_000)
        .map(|i| {
            let subject = if i % 3 == 0 { "A walrus" } else { "A heron" };
            let m = Message { folder, account, date: 1_780_000_000 + i, subject: subject.into(), ..Default::default() };
            s.mailbox.add_message(m).unwrap()
        })
        .collect();
    s.mailbox_changed();
    s.wait_for_word_index();
    for query in ["walrus", "a wal", "-walrus", "\"a walrus\""] {
        let params = json!({"folder": folder, "query": query, "limit": 10_000});
        let mut reader = s.reader(&params);
        let ours = s.run("mail.list", &params).unwrap();
        for id in ids.iter().step_by(7) {
            let m = s.mailbox.message_mut(*id).unwrap();
            m.read = !m.read;
        }
        s.mailbox_changed();
        s.wait_for_word_index();
        let theirs = reader.run("mail.list", &params).unwrap();
        assert!(theirs == ours, "{query}: {} but {}", theirs["total"], ours["total"]);
        assert!(ours["total"].as_u64().unwrap() > 1_000);
    }
}

/// What one search read is there for the next, as in one session; but never for a message that
/// changed since.
#[test]
fn the_bodies_read_go_on_to_the_next() {
    let tmp = Temp::new("reader-bodies");
    let path = saved(&tmp);
    let mut s = session(&path, false);
    let params = json!({"folder": "inbox", "query": "zymurgy"});
    let search = |s: &mut Session, bodies: Bodies| {
        let mut reader = s.reader(&params);
        reader.bring(bodies);
        let answer = reader.run("mail.list", &params).unwrap();
        (answer, reader.finish().bodies)
    };
    let (first, bodies) = search(&mut s, Bodies::default());
    assert_eq!((&first["total"], &first["unsearched"]), (&json!(4), &json!(0)));
    // No time to read any more: what was read before is still searched.
    s.search_time = Duration::ZERO;
    let (again, bodies) = search(&mut s, bodies);
    assert_eq!(again, first);
    let changed: Id = first["messages"][0]["id"].as_u64().unwrap();
    s.run("mail.flag", &json!({"id": changed})).unwrap();
    let (after, _) = search(&mut s, bodies);
    assert_eq!((&after["total"], &after["unsearched"]), (&json!(3), &json!(1)), "the one that changed is to be read again");
}

#[test]
fn it_stops_when_nobody_waits() {
    let tmp = Temp::new("reader-stops");
    let path = saved(&tmp);
    let mut s = session(&path, false);
    let message = *s.mailbox.messages.keys().next().unwrap();
    s.run("people.new", &json!({"displayName": "Robin Vale", "email": "robin@mail.example"})).unwrap();
    for (id, params) in [
        ("mail.list", json!({"folder": "inbox", "query": "zymurgy"})),
        ("file.exportFolder", json!({})),
        ("file.exportContacts", json!({})),
        ("file.print", json!({"what": "messages", "ids": [message]})),
        ("file.saveAsPdf", json!({"what": "contacts"})),
    ] {
        let gone = Arc::new(AtomicBool::new(false));
        let mut reader = s.reader(&params);
        let seen = gone.clone();
        reader.stop_when(move || seen.load(Ordering::Relaxed));
        gone.store(true, Ordering::Relaxed);
        match reader.run(id, &params) {
            Ok(answer) => assert_eq!(answer["unsearched"], MESSAGES, "{id}"),
            Err(e) => assert!(e.to_string().contains("nobody waits"), "{id}: {e}"),
        }
    }
}

#[test]
fn it_runs_nothing_that_does_more_than_read() {
    let mut s = Session::empty();
    for id in ["mail.markAllRead", "view.search", "folder.new", "no.such"] {
        assert!(s.reader(&json!({})).run(id, &json!({})).is_err(), "{id}");
    }
    let registry = s.registry.clone();
    for id in crate::IN_BACKGROUND {
        assert!(!registry.get(id).unwrap().mutates, "{id}");
    }
}
