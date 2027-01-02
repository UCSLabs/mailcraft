// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! How long an agent's `mail.list` takes, a folder at a time, over a large mailbox: 200,000
//! messages in 100 folders, with the word index and without; how long everything else takes that
//! an agent may ask and that changes nothing in the mailbox; and what a change costs while a copy
//! of the session is read. Ignored by `cargo test`; run it with
//!
//! ```text
//! cargo test --release -p mailcraft-engine agent_list_bench -- --ignored --nocapture
//! ```

use std::time::Instant;

use mailcraft_model::{Address, Body, Id};
use mailcraft_time::{Date, DateTime};
use serde_json::json;

use crate::*;

fn now() -> i64 {
    DateTime::new(Date::new(2026, 10, 14).unwrap(), 16, 0, 0).unwrap().to_timestamp(0)
}

/// The sample mailbox with `n` more messages shared out among 100 folders, a quarter of them HTML.
fn session(n: usize) -> (Session, Vec<Id>) {
    let mut s = Session::at(sample::mailbox(now(), 0), now(), 0);
    let account = s.mailbox.default_account().unwrap().id;
    let folders: Vec<Id> = (0..100).map(|i| s.mailbox.add_folder(account, None, &format!("Project {i}")).unwrap()).collect();
    let template = s.mailbox.messages.values().find(|m| !m.draft).map(|m| (**m).clone()).unwrap();
    let filler = "Thank you for the notes of last week; the figures are in the sheet as agreed. ".repeat(12);
    for i in 0..n {
        let mut m = template.clone();
        m.id = 0;
        m.folder = folders[i % folders.len()];
        m.subject = format!("Message {i}");
        m.message_id = format!("<m{i}@example.org>");
        m.from = Address { name: format!("Person {}", i % 700), email: format!("person{}@example.org", i % 700) };
        (m.date, m.received) = (now() - 60 * (i as i64 + 1), 0);
        let word = if i % 50 == 0 { "invoice" } else { "report" };
        let text = format!("The {word} for week {i}. {filler}");
        let html = (i % 4 == 0).then(|| format!("<html><body><p>{text}</p></body></html>"));
        m.body = Body { text, html };
        (m.attachments, m.hidden_text, m.kept) = (Vec::new(), String::new(), None);
        s.mailbox.add_message(m).unwrap();
    }
    s.mailbox_changed();
    (s, folders)
}

fn line(what: &str, mut ms: Vec<f64>) {
    let sum: f64 = ms.iter().sum();
    ms.sort_by(|a, b| a.total_cmp(b));
    println!("{what:<46} median {:8.2} ms, longest {:8.2} ms, all {:8.0} ms", ms[ms.len() / 2], ms[ms.len() - 1], sum);
}

fn measure(s: &mut Session, folders: &[Id], with: &str) {
    for (name, query) in [("no query", ""), ("from:", "from:person12"), ("words", "invoice week"), ("a phrase", "\"invoice for week\"")] {
        for agent in [false, true] {
            let (mut asked, mut own) = (Vec::new(), Vec::new());
            for f in folders {
                s.agent = agent.then(Vec::new);
                let start = Instant::now();
                s.run("mail.list", &json!({"folder": f, "query": query, "limit": 50})).unwrap();
                asked.push(start.elapsed().as_secs_f64() * 1000.0);
                s.agent = None;
                let start = Instant::now();
                let _ = s.rows();
                own.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            let who = if agent { "agent" } else { "script" };
            line(&format!("{with}, {name}, {who}"), asked);
            line("    the window's own list after it", own);
        }
        // The same in the background: what the window's thread does for it, and the reader's.
        let (mut copied, mut read, mut own) = (Vec::new(), Vec::new(), Vec::new());
        let mut bodies = Bodies::default();
        for f in folders {
            let params = json!({"folder": f, "query": query, "limit": 50});
            let start = Instant::now();
            let mut reader = s.reader(&params);
            copied.push(start.elapsed().as_secs_f64() * 1000.0);
            reader.for_agent(Vec::new());
            let start = Instant::now();
            reader.bring(bodies);
            reader.run("mail.list", &params).unwrap();
            bodies = reader.finish().bodies;
            read.push(start.elapsed().as_secs_f64() * 1000.0);
            let start = Instant::now();
            let _ = s.rows();
            own.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        line(&format!("{with}, {name}, read in the background"), read);
        line("    the window's share of it", copied);
        line("    the window's own list after it", own);
    }
}

#[test]
#[ignore]
fn agent_list_bench() {
    let n: usize = std::env::var("MAILCRAFT_AGENT_BENCH_MESSAGES").ok().and_then(|v| v.parse().ok()).unwrap_or(200_000);
    let (mut s, folders) = session(n);
    s.view.folder = folders[0];
    let _ = s.rows();
    let start = Instant::now();
    let copy = s.mailbox.clone();
    println!("a copy of the mailbox: {:.3} ms", start.elapsed().as_secs_f64() * 1000.0);
    let start = Instant::now();
    assert!(copy == s.mailbox);
    println!("compared with it: {:.3} ms", start.elapsed().as_secs_f64() * 1000.0);
    let start = Instant::now();
    assert!(crate::agent::overstep("mail.move", &copy, &s.mailbox, None, &[]).is_none());
    println!("looked at for what an agent may not do: {:.3} ms", start.elapsed().as_secs_f64() * 1000.0);
    drop(copy);
    measure(&mut s, &folders, "no index");
    let dir = std::env::temp_dir().join(format!("mailcraft-agent-list-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    s.path = Some(dir.join("mailbox.mailcraft"));
    s.index_words = true;
    s.wait_for_word_index();
    measure(&mut s, &folders, "word index");
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// Word `i` of a made-up vocabulary: four syllables, every one beginning with a letter of its own.
fn word(i: usize) -> String {
    const SYLLABLES: [&str; 20] =
        ["wa", "be", "ci", "do", "fu", "ga", "he", "ji", "ko", "lu", "ma", "ne", "pi", "ro", "su", "ta", "ve", "wi", "yo", "zu"];
    [i, i / 20, i / 400, i / 8_000].map(|i| SYLLABLES[i % 20]).concat()
}

/// How long a search of every mailbox read in the background keeps the window from the word index:
/// the window's thread asks for it without a pause meanwhile, so its longest wait is about as long
/// as the index is held at a time.
#[test]
#[ignore]
fn agent_list_bench_of_the_index_held() {
    let n: usize = std::env::var("MAILCRAFT_AGENT_BENCH_MESSAGES").ok().and_then(|v| v.parse().ok()).unwrap_or(200_000);
    let (mut s, folders) = session(n);
    let dir = std::env::temp_dir().join(format!("mailcraft-index-held-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    s.path = Some(dir.join("mailbox.mailcraft"));
    s.index_words = true;
    s.search_time = std::time::Duration::from_secs(600);
    (s.view.folder, s.view.scope) = (folders[0], Scope::Everywhere);
    let ids: Vec<Id> = s.mailbox.messages.keys().copied().collect();
    // Eighty different words more in each, half of them from a small part of the vocabulary: the
    // first letters of a word are the beginning of thousands, as in real mail.
    for (n, id) in ids.iter().enumerate() {
        let more: Vec<String> = (0..80_usize)
            .map(|i| {
                let any = n.wrapping_mul(7_919).wrapping_add(i.wrapping_mul(104_729));
                word(if i % 2 == 0 { any % 2_000 } else { any % 60_000 })
            })
            .collect();
        s.mailbox.message_mut(*id).unwrap().body.text.push_str(&more.join(" "));
    }
    s.mailbox_changed();
    for query in ["nosuchword", "invoice", "w", "wa", "t w z", "from:person"] {
        for changed in [false, true] {
            s.view.search = query.into();
            s.wait_for_word_index();
            let _ = s.rows();
            let params = json!({});
            let mut reader = s.reader(&params);
            if changed {
                // Each message another one than the copy has since, though the same to the index.
                for id in &ids {
                    let m = s.mailbox.message_mut(*id).unwrap();
                    m.read = !m.read;
                }
                s.mailbox_changed();
                s.wait_for_word_index();
            }
            let start = Instant::now();
            let search = std::thread::spawn(move || {
                let total = reader.run("mail.list", &params).unwrap()["total"].clone();
                drop(reader);
                total
            });
            let (mut longest, mut over) = (0.0_f64, 0);
            while !search.is_finished() {
                let wait = ms_of(|| {
                    let _ = s.word_index();
                });
                longest = longest.max(wait);
                over += usize::from(wait > 1.0);
            }
            let (took, total) = (start.elapsed().as_secs_f64() * 1000.0, search.join().unwrap());
            let what = if changed { "every message changed since" } else { "as it was" };
            println!("{n} messages, {query:<11} {what:<27} found {total:>6} in {took:7.1} ms; longest wait {longest:7.2} ms, {over} over 1 ms");
        }
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

/// This process's working set in MiB, as Windows says it; 0 elsewhere.
fn working_set() -> f64 {
    let pid = format!("PID eq {}", std::process::id());
    let said = std::process::Command::new("tasklist").args(["/fi", &pid, "/fo", "csv", "/nh"]).output();
    let said = said.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    let last = said.trim().rsplit(",\"").next().unwrap_or_default().to_string();
    let kib: String = last.chars().filter(char::is_ascii_digit).collect();
    kib.parse::<f64>().unwrap_or(0.0) / 1024.0
}

fn ms_of(f: impl FnOnce()) -> f64 {
    let start = Instant::now();
    f();
    start.elapsed().as_secs_f64() * 1000.0
}

/// The mailbox of [`session`] with 5,000 contacts, 5,000 events and 2,000 tasks as well, and a
/// message of 20 MB.
fn full(n: usize) -> (Session, Vec<Id>, Id) {
    let (mut s, folders) = session(n);
    let contact = s.mailbox.contacts.values().next().map(|c| (**c).clone()).unwrap();
    for i in 0..5_000 {
        let mut c = contact.clone();
        (c.id, c.display_name) = (0, format!("Person {}", i % 4_000));
        s.mailbox.add_contact(c);
    }
    let event = s.mailbox.events.values().next().map(|e| (**e).clone()).unwrap();
    let repeats = s.mailbox.events.values().find_map(|e| e.recurrence.clone());
    for i in 0..5_000 {
        let mut e = event.clone();
        (e.id, e.uid, e.title) = (0, format!("e{i}@example.org"), format!("Meeting {i}"));
        if i % 5 == 0 {
            e.recurrence = repeats.clone();
        }
        s.mailbox.add_event(e).unwrap();
    }
    let task = s.mailbox.tasks.values().next().map(|t| (**t).clone()).unwrap();
    for i in 0..2_000 {
        let mut t = task.clone();
        (t.id, t.title) = (0, format!("Task {i}"));
        s.mailbox.add_task(t);
    }
    let mut m = s.mailbox.messages.values().find(|m| m.folder == folders[0]).map(|m| (**m).clone()).unwrap();
    (m.id, m.message_id) = (0, "<large@example.org>".into());
    let text = "A line of the long report, as it was agreed.\n".repeat(450_000);
    m.body = Body { html: Some(format!("<html><body><p>{}</p></body></html>", text.replace('\n', "</p><p>"))), text };
    let large = s.mailbox.add_message(m).unwrap();
    s.mailbox_changed();
    (s, folders, large)
}

#[test]
#[ignore]
fn agent_list_bench_of_the_other_commands() {
    let n: usize = std::env::var("MAILCRAFT_AGENT_BENCH_MESSAGES").ok().and_then(|v| v.parse().ok()).unwrap_or(200_000);
    let (mut s, folders, large) = full(n);
    s.view.folder = folders[0];
    let mut in_second = s.mailbox.messages.values().filter(|m| m.folder == folders[1]).map(|m| m.id).collect::<Vec<_>>().into_iter();
    let (some, other) = (in_second.next().unwrap(), in_second.next().unwrap());
    let account = s.mailbox.default_account().unwrap().id;
    let mut asked: Vec<(String, serde_json::Value)> = vec![
        ("mail.get".into(), json!({"id": large})),
        ("mail.viewSource".into(), json!({"id": large})),
        ("mail.details".into(), json!({"id": large})),
        ("mail.senders".into(), json!({"folder": folders[0]})),
        ("folder.properties".into(), json!({"account": account})),
        ("calendar.list".into(), json!({"from": "2000-01-01", "to": "2050-01-01"})),
        ("calendar.search".into(), json!({"query": "meeting"})),
        ("view.search".into(), json!({"query": "invoice"})),
        ("view.search".into(), json!({"query": ""})),
        ("people.search".into(), json!({"query": "person"})),
        ("compose.suggest".into(), json!({"query": "person"})),
        ("account.offlineSize".into(), json!({"account": account, "keepOffline": "1w"})),
        ("folder.select".into(), json!({"id": folders[2]})),
        ("file.exportFolder".into(), json!({"id": folders[3]})),
        ("file.print".into(), json!({"id": large})),
        ("mail.markAllRead".into(), json!({"folder": folders[4]})),
        ("mail.move".into(), json!({"ids": [other], "folder": folders[5]})),
        ("mail.flag".into(), json!({"id": some})),
        ("mail.delete".into(), json!({"ids": [other]})),
        ("edit.undo".into(), json!({})),
    ];
    let registry = s.registry.clone();
    for id in crate::agent::runnable() {
        // (Another mailbox opened is none to measure on.)
        let opens = matches!(id, "file.new" | "file.open");
        if !opens && registry.get(id).is_some_and(|c| !c.mutates) && !asked.iter().any(|(x, _)| x == id) {
            asked.push((id.to_string(), json!({})));
        }
    }
    let mut slow = Vec::new();
    for (id, params) in asked {
        let mut longest = 0.0_f64;
        let mut said = "";
        for _ in 0..2 {
            // Each after a change, which is when what is kept is worked out again.
            s.agent = None;
            s.run("mail.toggleRead", &json!({"ids": [some]})).ok();
            s.sel.messages = vec![some];
            s.agent = Some(crate::agent::Class::ALL.to_vec());
            let mut ok = true;
            longest = longest.max(ms_of(|| ok = s.run(&id, &params).is_ok()));
            said = if ok { "" } else { "(refused)" };
        }
        if longest >= 5.0 {
            slow.push((longest, format!("{id} {said}")));
        }
    }
    s.agent = None;
    slow.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("over 5 ms, the longer of two runs, each after a change:");
    for (ms, id) in slow {
        println!("  {id:<44} {ms:9.2} ms");
    }
    println!("engine.commands' list of catalog: {:.2} ms", ms_of(|| drop(catalog::parity(&s.registry))));

    // What the copy costs, and a change made while it is alive.
    let params = json!({"folder": folders[0], "query": "invoice"});
    let some = s.mailbox.messages.values().find(|m| m.folder == folders[7]).map(|m| m.id).unwrap();
    let one = json!({"ids": [some]});
    let all = json!({"folder": folders[6]});
    for held in [false, true] {
        let what = if held { "while a copy is read" } else { "with none" };
        let mut times = Vec::new();
        for _ in 0..20 {
            let reader = held.then(|| s.reader(&params));
            times.push(ms_of(|| drop(s.run("mail.toggleRead", &one).unwrap())));
            drop(reader);
        }
        line(&format!("one message marked, {what}"), times);
        let mut times = Vec::new();
        for i in 0..10 {
            let id = if i % 2 == 0 { "mail.markAllRead" } else { "edit.undo" };
            let reader = held.then(|| s.reader(&params));
            times.push(ms_of(|| drop(s.run(id, &all))));
            drop(reader);
        }
        line(&format!("a folder of 2,000 marked, {what}"), times);
    }
    let before = working_set();
    let copies: Vec<Reader> = (0..100).map(|_| s.reader(&params)).collect();
    println!("memory: {before:.0} MiB, a copy {:.2} MiB", (working_set() - before) / 100.0);
    println!("a copy let go of: {:.2} ms", ms_of(|| drop(copies)) / 100.0);
}
