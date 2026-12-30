// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A flood of searches from agents leaves the window to its owner: it goes on drawing and taking
//! keys, whatever is asked and by however many. Counted in frames, never in time: a search takes
//! what it takes on the computer the tests run on.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::channel;

use egui::Key;
use mailcraft_engine::Session;
use mailcraft_model::Id;
use serde_json::json;

use crate::{ControlRequest, MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;
const CLIENTS: usize = 3;
/// Searches each client asks, one as soon as the last is answered.
const EACH: usize = 40;
/// Keys the owner presses meanwhile.
const KEYS: usize = 5;

/// The sample mailbox, with a folder of messages for the agents to search.
fn mailbox() -> (Session, Id) {
    let mut s = Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0);
    let account = s.mailbox.default_account().unwrap().id;
    let folder = s.mailbox.add_folder(account, None, "Project").unwrap();
    let template = s.mailbox.messages.values().find(|m| !m.draft).map(|m| (**m).clone()).unwrap();
    for i in 0..600_i64 {
        let mut m = template.clone();
        (m.id, m.folder, m.date) = (0, folder, NOW - 60 * i);
        m.message_id = format!("<flood{i}@example.org>");
        m.body.text = format!("The report for week {i}. {}", "The figures are in the sheet as agreed. ".repeat(20));
        m.body.html = None;
        s.mailbox.add_message(m).unwrap();
    }
    s.mailbox_changed();
    (s, folder)
}

#[test]
fn the_window_takes_the_owners_keys_while_agents_search_without_a_pause() {
    let (session, folder) = mailbox();
    let mut app = MailApp::new(session, Services::default());
    app.autosave = false;
    let _ = app.execute("ui.dismissReminder", json!({"all": true}));
    app.run("folder.select", json!({"kind": "inbox"})).unwrap();
    app.run("mail.first", json!({})).unwrap();
    let mut h = crate::testing::TestWindow::new(1280.0, 560.0).show(app);
    h.run_steps(4);
    let rows: Vec<Id> = h.state_mut().session.rows().iter().map(|r| r.id).collect();

    let (tx, rx) = channel();
    h.state_mut().control_rx = Some(rx);
    let answered = Arc::new(AtomicUsize::new(0));
    let clients: Vec<_> = (0..CLIENTS)
        .map(|_| {
            let (tx, answered) = (tx.clone(), answered.clone());
            std::thread::spawn(move || {
                for _ in 0..EACH {
                    let (req, reply) = ControlRequest::new("mail.list", json!({"folder": folder, "query": "figures", "limit": 5}));
                    tx.send(req.from_agent(Vec::new())).unwrap();
                    let answer = reply.recv().unwrap();
                    assert_eq!(answer["result"]["total"], 600, "{answer}");
                    answered.fetch_add(1, Ordering::SeqCst);
                }
            })
        })
        .collect();
    drop(tx);

    // Each key moves the selection in the frame it came in, with the flood still coming.
    for (n, row) in (1..=KEYS).zip(rows.iter().skip(1)) {
        for pressed in [true, false] {
            h.event(egui::Event::Key { key: Key::ArrowDown, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
            h.step();
            assert_eq!(h.state().session.sel.messages, [*row], "the key was taken in its frame");
        }
        assert!(answered.load(Ordering::SeqCst) < CLIENTS * EACH, "the window stood still until the agents were done: key {n}");
    }
    // Then the rest: a frame is never given to more than one of them.
    let (already, mut frames) = (answered.load(Ordering::SeqCst), 0_usize);
    while !clients.iter().all(|c| c.is_finished()) {
        h.step();
        frames += 1;
        assert!(frames < 1_000_000, "the searches are never done");
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    for c in clients {
        c.join().unwrap();
    }
    assert_eq!(answered.load(Ordering::SeqCst), CLIENTS * EACH);
    assert!(frames + CLIENTS >= CLIENTS * EACH - already, "{frames} frames for {} searches", CLIENTS * EACH - already);
    assert_eq!(h.state().session.sel.messages, [rows[KEYS]], "and what the owner selected is as it was");
}
