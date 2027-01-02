// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The control channel's requests in line ([`crate::control_queue`]): in order for each client,
//! in turns between them, the owner first, a limit to how many wait, and what an agent may do
//! judged on the window as it is when it is answered. A frame here is one run of the queue.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

use mailcraft_engine::Session;
use mailcraft_engine::agent::Class;
use mailcraft_model::sync::ServerMessage;
use mailcraft_model::{Id, Message};
use serde_json::{Value, json};

use crate::control_queue::{ANOTHER_MAILBOX, Asker, FULL, HELD_MOST_MS, MOST_WAITING, OWNER_QUIET_MS, new_client};
use crate::{ControlRequest, MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

struct Window {
    app: MailApp,
    ctx: egui::Context,
    tx: Sender<ControlRequest>,
}

/// The window on the sample mailbox, one request a frame.
fn window() -> Window {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.run("folder.select", json!({"kind": "inbox"})).unwrap();
    let _ = app.session.rows();
    let (tx, rx) = channel();
    app.control_rx = Some(rx);
    app.control_queue.slice_ms = 0.0;
    Window { app, ctx: egui::Context::default(), tx }
}

impl Window {
    fn send(&self, client: u64, agent: bool, method: &str, params: Value) -> (Receiver<Value>, Asker) {
        let (req, reply) = ControlRequest::new(method, params);
        let req = if agent { req.from_agent(Vec::new()) } else { req }.from_client(client);
        let asker = req.asker.clone();
        self.tx.send(req).unwrap();
        (reply, asker)
    }

    fn ask(&self, client: u64, method: &str, params: Value) -> Receiver<Value> {
        self.send(client, true, method, params).0
    }

    /// As the owner's own script.
    fn ask_own(&self, client: u64, method: &str, params: Value) -> Receiver<Value> {
        self.send(client, false, method, params).0
    }

    fn frame(&mut self) {
        self.app.drain_control(&self.ctx);
    }

    /// A frame in which the owner did `events`.
    fn frame_with(&mut self, events: Vec<egui::Event>) {
        let ctx = self.ctx.clone();
        ctx.run_ui(egui::RawInput { events, ..Default::default() }, |ui| self.app.drain_control(ui.ctx())).drop_without_applying_deltas();
    }

    /// Frames until `reply` is there: the reading thread takes the time it takes.
    fn answer(&mut self, reply: &Receiver<Value>) -> Value {
        for _ in 0..60_000 {
            if let Ok(answer) = reply.try_recv() {
                return answer;
            }
            self.frame();
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("never answered");
    }

    fn first(&mut self) -> Id {
        self.app.session.rows()[0].id
    }

    /// The owner opens another file with the same mail, so that every id is there too; the message
    /// `id` has another subject in it.
    fn open_another(&mut self, id: Id) {
        let mut other = self.app.session.mailbox.clone();
        other.message_mut(id).unwrap().subject = OTHERS.into();
        let bytes = mailcraft_engine::io::write_mailbox(&other).unwrap();
        let data = mailcraft_engine::cmd::base64_encode(&bytes);
        self.app.execute("file.open", json!({"name": "other.mailcraft", "data": data})).unwrap();
        assert_eq!(self.app.session.mailbox.message(id).unwrap().subject, OTHERS);
    }

    /// A folder of three plain messages, in order of id.
    fn reports(&mut self) -> (Id, Vec<Id>) {
        let mb = &mut self.app.session.mailbox;
        let account = mb.default_account().unwrap().id;
        let folder = mb.add_folder(account, None, "Reports").unwrap();
        let mut add = |i: i64| {
            let mut m = Message { account, folder, date: NOW - i, subject: format!("Report {i}"), ..Default::default() };
            m.body.text = format!("The text of report {i}.");
            mb.add_message(m).unwrap()
        };
        let ids = (0..3).map(&mut add).collect();
        self.app.session.mailbox_changed();
        self.app.session.print_fallbacks = Some(Vec::new());
        (folder, ids)
    }
}

/// The subject a message has in the mailbox opened in the place of the first.
const OTHERS: &str = "Of the other mailbox";

fn typed() -> Vec<egui::Event> {
    vec![egui::Event::Text("a".into())]
}

#[test]
fn a_clients_requests_run_in_order_and_each_sees_what_the_last_one_changed() {
    let mut w = window();
    let (id, me) = (w.first(), new_client());
    let list = json!({"folder": "inbox", "query": "is:flagged"});
    let before = w.ask(me, "mail.list", list.clone());
    let flag = w.ask(me, "mail.flag", json!({"id": id}));
    let after = w.ask(me, "engine.execute", json!({"command": "mail.list", "params": list}));
    // The first is read in the background; nothing of the same client's overtakes it.
    w.frame();
    assert!(flag.try_recv().is_err());
    let after = w.answer(&after);
    let (before, flag) = (before.try_recv().unwrap(), flag.try_recv().unwrap());
    assert_eq!(flag["ok"], true, "{flag}");
    let lists = |v: &Value| v["result"]["messages"].as_array().unwrap().iter().any(|m| m["id"] == id);
    assert!(!lists(&before) && lists(&after), "{before} then {after}");
}

#[test]
fn what_is_read_is_what_the_command_answers_and_the_list_in_view_stands() {
    let mut w = window();
    let (builds, view) = (w.app.session.list_builds(), serde_json::to_value(&w.app.session.view).unwrap());
    for params in [json!({"folder": "inbox"}), json!({"query": "from:ada", "limit": 3}), json!({"folder": "no such"})] {
        let reply = w.ask(new_client(), "mail.list", params.clone());
        let read = w.answer(&reply);
        assert_eq!(w.app.session.list_builds(), builds, "the window's own list wasn't touched");
        let mut here = Session::at(w.app.session.mailbox.clone(), NOW, 0);
        here.view = w.app.session.view.clone();
        let here = here.run("mail.list", &params);
        assert_eq!(read, here.map_or_else(|e| json!({"ok": false, "error": e.to_string()}), |v| json!({"ok": true, "result": v})));
    }
    assert_eq!(serde_json::to_value(&w.app.session.view).unwrap(), view);
}

#[test]
fn clients_take_turns() {
    let mut w = window();
    let (many, few) = (new_client(), new_client());
    let many: Vec<_> = (0..10).map(|_| w.ask(many, "app.status", json!({}))).collect();
    let few = w.ask(few, "app.status", json!({}));
    w.frame();
    w.frame();
    assert!(few.try_recv().is_ok(), "the second client's turn is the second");
    assert_eq!(many.iter().filter(|r| r.try_recv().is_ok()).count(), 1);
    // And while one client's search runs, the others' other requests do too.
    let search = w.ask(new_client(), "mail.list", json!({"query": "report"}));
    let status = w.ask(new_client(), "app.status", json!({}));
    for _ in 0..12 {
        w.frame();
    }
    assert!(status.try_recv().is_ok());
    assert_eq!(w.answer(&search)["ok"], true);
}

/// Changes run on the window's thread, but a row of them leaves a frame between.
#[test]
fn changes_in_a_row_let_frames_through() {
    let mut w = window();
    let (id, me) = (w.first(), new_client());
    let replies: Vec<_> = (0..8).map(|_| w.ask(me, "mail.flag", json!({"id": id}))).collect();
    for done in 1..=replies.len() {
        w.frame();
        assert!(replies[done - 1].try_recv().is_ok_and(|v| v["ok"] == true));
        assert!(replies.get(done).is_none_or(|r| r.try_recv().is_err()), "one a frame");
    }
}

#[test]
fn the_owner_comes_first() {
    let mut w = window();
    (w.app.control_queue.quiet_ms, w.app.control_queue.held_most_ms) = (f64::INFINITY, f64::INFINITY);
    let reply = w.ask(new_client(), "app.status", json!({}));
    w.frame_with(typed());
    for _ in 0..20 {
        w.frame_with(Vec::new());
    }
    assert!(reply.try_recv().is_err(), "the owner is at work");
    // Moving the pointer isn't work, nor is what the control channel types itself.
    w.app.control_queue.quiet_ms = 0.0;
    w.frame_with(vec![egui::Event::PointerMoved(egui::pos2(1.0, 1.0))]);
    assert!(reply.try_recv().is_ok());
    let mut w = window();
    w.app.control_queue.quiet_ms = f64::INFINITY;
    let reply = w.ask(new_client(), "app.status", json!({}));
    w.app.driven = true;
    w.frame_with(typed());
    assert!(reply.try_recv().is_ok());
    w.app.driven = false;
}

/// How long, by a clock of the test's own: a quarter of a second after the owner last did something,
/// and a second at most of an owner who never stops.
#[test]
fn the_owner_holds_a_request_up_for_a_moment_and_at_most_a_second() {
    let mut w = window();
    let time = Rc::new(Cell::new(NOW as f64 * 1000.0));
    let clock = time.clone();
    w.app.control_queue.clock = Box::new(move || clock.get());
    w.app.control_queue.quiet_ms = OWNER_QUIET_MS;
    let later = |ms: f64| time.set(time.get() + ms);
    let ask = |w: &Window| w.ask(new_client(), "app.status", json!({}));

    let reply = ask(&w);
    w.frame_with(typed());
    later(OWNER_QUIET_MS - 1.0);
    w.frame_with(Vec::new());
    assert_eq!(reply.try_recv(), Err(TryRecvError::Empty), "the owner may go on");
    later(1.0);
    w.frame_with(Vec::new());
    assert!(reply.try_recv().is_ok(), "the owner is done");

    // They type on, a key every tenth of a second; twice, as the next request waits anew.
    for _ in 0..2 {
        let reply = ask(&w);
        w.frame_with(typed());
        let mut held = 0.0;
        while held + 100.0 < HELD_MOST_MS {
            later(100.0);
            held += 100.0;
            w.frame_with(typed());
            assert_eq!(reply.try_recv(), Err(TryRecvError::Empty), "after {held} ms");
        }
        later(HELD_MOST_MS - held);
        w.frame_with(typed());
        assert!(reply.try_recv().is_ok(), "not for ever");
        later(100.0);
    }
}

#[test]
fn no_more_than_so_many_wait_and_agents_leave_room_for_the_owners_scripts() {
    let mut w = window();
    let agents: Vec<_> = (0..MOST_WAITING + 3).map(|_| w.ask(new_client(), "app.status", json!({}))).collect();
    let (own, _) = w.send(new_client(), false, "app.status", json!({}));
    (w.app.control_queue.quiet_ms, w.app.control_queue.held_most_ms) = (f64::INFINITY, f64::INFINITY);
    w.frame_with(typed());
    let refused: Vec<Value> = agents.iter().filter_map(|r| r.try_recv().ok()).collect();
    assert_eq!(refused, vec![json!({"ok": false, "error": FULL}); 3]);
    w.app.control_queue.quiet_ms = 0.0;
    assert_eq!(w.answer(&own)["ok"], true);
    for reply in &agents[..MOST_WAITING] {
        assert_eq!(w.answer(reply)["ok"], true);
    }
}

#[test]
fn a_client_that_has_gone_is_not_worked_for() {
    let mut w = window();
    let (id, gone) = (w.first(), new_client());
    let (search, asker) = w.send(gone, true, "mail.list", json!({"query": "report"}));
    let (flag, flag_asker) = w.send(gone, true, "mail.flag", json!({"id": id}));
    w.frame();
    asker.left();
    flag_asker.left();
    let flagged = w.app.session.mailbox.message(id).unwrap().flag;
    let next = w.ask(new_client(), "mail.list", json!({"folder": "inbox"}));
    assert_eq!(w.answer(&next)["ok"], true, "the next client's turn comes");
    assert_eq!(
        (search.try_recv(), flag.try_recv()),
        (Err(std::sync::mpsc::TryRecvError::Disconnected), Err(std::sync::mpsc::TryRecvError::Disconnected))
    );
    assert_eq!(w.app.session.mailbox.message(id).unwrap().flag, flagged, "its change wasn't made");
    // Nor is one whose time was up, which was told that nothing was done.
    let (list, asker) = w.send(new_client(), true, "mail.list", json!({}));
    asker.timed_out();
    let (flag, asker) = w.send(new_client(), true, "mail.flag", json!({"id": id}));
    asker.timed_out();
    w.frame();
    assert_eq!(list.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected));
    assert_eq!(flag.try_recv(), Err(std::sync::mpsc::TryRecvError::Disconnected));
    assert_eq!(w.app.session.mailbox.message(id).unwrap().flag, flagged);
}

/// A caller that stops waiting while its request is read apart is told that nothing was done, and
/// nothing is, though the reading thread had it ready.
#[test]
fn what_is_read_apart_is_taken_in_only_when_it_is_answered() {
    let mut w = window();
    let (folder, _) = w.reports();
    let export = json!({"id": folder});
    let (request, reply) = ControlRequest::new("file.exportFolder", export.clone());
    let ticket = request.ticket().clone();
    w.tx.send(request).unwrap();
    w.frame();
    // (Its connection hasn't told the queue yet: the ticket alone stops it.)
    let said = crate::control::unanswered(&ticket, false);
    assert_eq!(said["reason"], "notTakenIn", "{said}");
    let next = w.ask(new_client(), "mail.list", json!({"folder": "inbox"}));
    assert_eq!(w.answer(&next)["ok"], true);
    assert_eq!(reply.try_recv(), Err(TryRecvError::Disconnected));
    // Answered, it was taken in.
    let (request, reply) = ControlRequest::new("file.exportFolder", export);
    let ticket = request.ticket().clone();
    w.tx.send(request).unwrap();
    assert_eq!(w.answer(&reply)["ok"], true);
    assert!(!ticket.give_up());
}

/// But a file takes as long as it takes: an export is taken in when its reading begins, and goes on
/// when its caller's time is up, also when it has to be read again. Its caller is told that it may
/// still be done. One whose reading hadn't begun by then never is.
#[test]
fn a_file_is_written_though_its_caller_stopped_waiting() {
    let mut w = window();
    let (folder, ids) = w.reports();
    let dir = std::env::temp_dir().join(format!("mailcraft-queue-slow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let export = |w: &Window, client: u64, name: &str| {
        let path = dir.join(name);
        let (request, _) = ControlRequest::new("file.exportFolder", json!({"id": folder, "path": path.to_string_lossy()}));
        let (ticket, asker) = (request.ticket().clone(), request.asker.clone());
        w.tx.send(request.from_client(client)).unwrap();
        // As the connection does once it has waited long enough.
        let time_up = move || {
            let said = crate::control::unanswered(&ticket, false);
            asker.timed_out();
            said["reason"].clone()
        };
        (path, time_up)
    };
    let me = new_client();
    let (begun, begun_time_up) = export(&w, me, "begun.mbox");
    let (waiting, waiting_time_up) = export(&w, new_client(), "waiting.mbox");
    w.frame();
    assert_eq!((begun_time_up(), waiting_time_up()), (json!("maybeDone"), json!("notTakenIn")));
    // (A message deleted for good meanwhile: it is read again, its caller long gone.)
    w.app.session.run("mail.deletePermanently", &json!({"id": ids[0]})).unwrap();
    // What its client asks next is answered once it is done.
    let next = w.ask_own(me, "app.status", json!({}));
    assert_eq!(w.answer(&next)["ok"], true);
    let text = std::fs::read_to_string(&begun).unwrap();
    let holds = |i: usize| text.contains(&format!("The text of report {i}."));
    assert_eq!([holds(0), holds(1), holds(2)], [false, true, true], "{text}");
    let list = w.ask(new_client(), "mail.list", json!({"folder": "inbox"}));
    assert_eq!(w.answer(&list)["ok"], true);
    assert!(!waiting.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// MailCraft closes: what is being read, what waits in line and what is still in the channel is
/// each answered that it wasn't carried out.
#[test]
fn closing_answers_all_that_wait_in_line() {
    let mut w = window();
    let (id, me) = (w.first(), new_client());
    let list = w.ask(me, "mail.list", json!({"folder": "inbox"}));
    let flag = w.ask(me, "mail.flag", json!({"id": id}));
    w.frame();
    let late = w.ask(new_client(), "mail.flag", json!({"id": id}));
    let flagged = w.app.session.mailbox.message(id).unwrap().flag;
    w.app.answer_before_leaving();
    for reply in [list, flag, late] {
        let said = reply.try_recv().unwrap();
        assert_eq!((&said["ok"], &said["reason"]), (&json!(false), &json!("notTakenIn")), "{said}");
    }
    assert_eq!(w.app.session.mailbox.message(id).unwrap().flag, flagged);
}

// ---- what an agent may, when it is answered ----

/// What was asked of a mailbox that another took the place of is answered with an error, whether it
/// was being read or waited in line: never with the other's mail, nor done to a message of the
/// other's that has the same id.
#[test]
fn nothing_asked_of_one_mailbox_reaches_another_opened_meanwhile() {
    let mut w = window();
    let id = w.first();
    let list = w.ask(new_client(), "mail.list", json!({"folder": "inbox"}));
    let again = w.ask(new_client(), "mail.list", json!({"folder": "inbox"}));
    let flag = w.ask(new_client(), "mail.flag", json!({"id": id}));
    let status = w.ask(new_client(), "app.status", json!({}));
    // The first list is begun, the rest is in line.
    w.frame();
    w.open_another(id);
    let flagged = w.app.session.mailbox.message(id).unwrap().flag;
    w.frame();
    for reply in [&list, &again, &flag] {
        assert_eq!(reply.try_recv(), Ok(json!({"ok": false, "error": ANOTHER_MAILBOX})));
    }
    assert_eq!(w.answer(&status)["ok"], true, "that is about the program");
    assert_eq!(w.app.session.mailbox.message(id).unwrap().flag, flagged);
    // Asked now, it is the other mailbox's.
    let get = w.ask(new_client(), "mail.list", json!({"folder": "inbox"}));
    let rows = w.answer(&get)["result"]["messages"].clone();
    assert!(rows.as_array().unwrap().iter().any(|m| m["subject"] == OTHERS), "{rows}");
}

/// A script that opens another mailbox itself goes on in that one.
#[test]
fn a_client_that_opens_another_mailbox_asks_of_that_one_next() {
    let mut w = window();
    let me = new_client();
    let new = w.ask_own(me, "file.new", json!({}));
    assert_eq!(w.answer(&new)["ok"], true);
    let list = w.ask_own(me, "mail.list", json!({"folder": "inbox"}));
    let answer = w.answer(&list);
    assert_eq!((&answer["ok"], &answer["result"]["total"]), (&json!(true), &json!(0)), "{answer}");
}

/// Nor what was still in the channel, however much was before it: more than the window takes in at a
/// time.
#[test]
fn nothing_left_in_the_channel_reaches_another_mailbox() {
    let mut w = window();
    let id = w.first();
    let many: Vec<_> = (0..MOST_WAITING * 4).map(|_| w.ask(new_client(), "app.status", json!({}))).collect();
    let flag = w.ask(new_client(), "mail.flag", json!({"id": id}));
    let status = w.ask(new_client(), "app.status", json!({}));
    w.frame();
    assert!(flag.try_recv().is_err());
    w.open_another(id);
    let flagged = w.app.session.mailbox.message(id).unwrap().flag;
    assert_eq!(w.answer(&flag), json!({"ok": false, "error": ANOTHER_MAILBOX}));
    assert_eq!(w.app.session.mailbox.message(id).unwrap().flag, flagged, "nothing was done in the other mailbox");
    assert_eq!(w.answer(&status)["ok"], true, "that is about the program");
    assert_eq!(many.iter().filter(|r| r.try_recv().is_ok_and(|v| v["ok"] == true)).count(), MOST_WAITING);
}

/// Nor does an agent whose other mailbox the owner agreed to have to ask again.
#[test]
fn an_agent_let_open_another_mailbox_asks_of_that_one_next() {
    let mut w = window();
    let me = new_client();
    // (The messages it takes out of view are gone for the agent: that it was allowed before.)
    let (request, new) = ControlRequest::new("file.new", json!({}));
    w.tx.send(request.from_agent(vec![Class::Delete]).from_client(me)).unwrap();
    w.frame();
    assert_eq!(w.app.asking.front().map(|a| a.class), Some(Class::Mailbox));
    crate::agent_gate::answer(&mut w.app, true);
    let answer = new.try_recv().unwrap();
    assert_eq!(answer["ok"], true, "{answer}");
    let list = w.ask(me, "mail.list", json!({"folder": "inbox"}));
    assert_eq!(w.answer(&list)["result"]["total"], 0);
}

/// A message is given at once while somebody's search runs; one with a very long text is read
/// apart, and not given when it was deleted for good meanwhile.
#[test]
fn a_very_long_message_is_read_apart_and_a_short_one_at_once() {
    let mut w = window();
    let short = w.first();
    let mut m = w.app.session.mailbox.message(short).unwrap().clone();
    (m.id, m.message_id, m.original) = (0, "<long@example.org>".into(), None);
    m.body.text = "A line of the long report.\n".repeat(60_000);
    let long = w.app.session.mailbox.add_message(m).unwrap();
    w.app.session.mailbox_changed();
    let search = w.ask(new_client(), "mail.list", json!({"query": "report"}));
    let get = w.ask(new_client(), "mail.get", json!({"id": short}));
    let far = w.ask(new_client(), "mail.get", json!({"id": long}));
    w.frame();
    w.frame();
    assert_eq!(get.try_recv().unwrap()["result"]["id"], short, "given on the window's thread");
    assert!(far.try_recv().is_err());
    assert_eq!(w.answer(&search)["ok"], true);
    assert_eq!(w.answer(&far)["result"]["id"], long);
    // (An id written `12.0` is the message 12 here too.)
    let (req, _reply) = ControlRequest::new("mail.get", json!({"id": long as f64}));
    let (_, params) = crate::control_queue::background(&w.app.session, &req).unwrap();
    assert_eq!(params["id"].as_u64(), Some(long));
    let far = w.ask(new_client(), "mail.get", json!({"id": long}));
    w.frame();
    w.app.session.run("mail.deletePermanently", &json!({"id": long})).unwrap();
    assert_eq!(w.answer(&far)["ok"], false);
}

/// Nor is a message named that the owner deleted for good meanwhile, or an account's they removed.
#[test]
fn what_went_meanwhile_is_not_told_of() {
    let mut w = window();
    let id = w.first();
    let reply = w.ask(new_client(), "mail.list", json!({"folder": "inbox"}));
    w.frame();
    w.app.session.run("mail.deletePermanently", &json!({"id": id})).unwrap();
    let answer = w.answer(&reply);
    let rows = answer["result"]["messages"].as_array().unwrap();
    assert!(!rows.is_empty() && rows.iter().all(|m| m["id"] != id), "{answer}");

    let account = w.app.session.mailbox.message(rows[0]["id"].as_u64().unwrap()).unwrap().account;
    let reply = w.ask(new_client(), "mail.list", json!({"query": "e"}));
    w.frame();
    w.app.session.run("account.remove", &json!({"id": account})).unwrap();
    let answer = w.answer(&reply);
    let rows = answer["result"]["messages"].as_array().cloned().unwrap_or_default();
    let here = |m: &Value| m["id"].as_u64().is_some_and(|id| w.app.session.mailbox.message(id).is_some());
    assert!(rows.iter().all(here), "{answer}");
}

/// Nor is what was deleted for good meanwhile in a folder written out, a print or the contacts.
#[test]
fn what_is_written_out_holds_nothing_deleted_meanwhile() {
    let mut w = window();
    let (folder, ids) = w.reports();
    let delete = |w: &mut Window, id: Id| w.app.session.run("mail.deletePermanently", &json!({"id": id})).unwrap();
    let export = w.ask(new_client(), "file.exportFolder", json!({"id": folder}));
    w.frame();
    delete(&mut w, ids[0]);
    let answer = w.answer(&export);
    assert_eq!((&answer["ok"], &answer["result"]["messages"]), (&json!(true), &json!(2)), "{answer}");
    for (command, id) in [("file.print", ids[1]), ("file.saveAsPdf", ids[2])] {
        let print = w.ask(new_client(), command, json!({"ids": [id]}));
        w.frame();
        delete(&mut w, id);
        assert_eq!(w.answer(&print)["ok"], false, "{command}: there is no such message any more");
    }
    let count = w.app.session.mailbox.contacts.len();
    let contact = *w.app.session.mailbox.contacts.keys().next().unwrap();
    let cards = w.ask(new_client(), "file.exportContacts", json!({}));
    w.frame();
    w.app.session.run("people.delete", &json!({"id": contact})).unwrap();
    assert_eq!(w.answer(&cards)["result"]["contacts"], count - 1);
}

/// A script's file is written once it has been read, also when its caller's time was up by then; not
/// when its client left or another mailbox was opened.
#[test]
fn a_file_is_written_unless_its_client_left_or_another_mailbox_was_opened() {
    let dir = std::env::temp_dir().join(format!("mailcraft-queue-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut w = window();
    let (folder, ids) = w.reports();
    let asked = [
        ("file.print", json!({"ids": [ids[0]]})),
        ("file.saveAsPdf", json!({"ids": [ids[0]]})),
        ("file.exportFolder", json!({"id": folder})),
        ("file.exportContacts", json!({})),
    ];
    for (n, (command, params)) in asked.iter().enumerate() {
        let to = |name: &str| {
            let path = dir.join(format!("{n}-{name}"));
            let mut params = params.clone();
            params["path"] = json!(path.to_string_lossy());
            (path, params)
        };
        let (path, params) = to("answered");
        let (reply, _) = w.send(new_client(), false, command, params);
        let answer = w.answer(&reply);
        assert_eq!((&answer["ok"], &answer["result"]["path"]), (&json!(true), &json!(path.to_string_lossy())), "{answer}");
        assert_eq!(answer["result"]["bytes"], std::fs::metadata(&path).unwrap().len());
        assert!(answer["result"].get("data").is_none());
        for (name, left) in [("late", false), ("left", true)] {
            let (path, params) = to(name);
            let (_reply, asker) = w.send(new_client(), false, command, params);
            w.frame();
            if left {
                asker.left()
            } else {
                asker.timed_out()
            }
            // (The next one is read once the thread is done with that.)
            let next = w.ask(new_client(), "mail.list", json!({"folder": "inbox"}));
            assert_eq!(w.answer(&next)["ok"], true);
            assert_eq!(path.exists(), !left, "{command}, {name}");
        }
    }
    // Where it can't be written, that is said.
    let nowhere = dir.join("no such folder").join("a.pdf");
    let reply = w.ask_own(new_client(), "file.saveAsPdf", json!({"ids": [ids[0]], "path": nowhere.to_string_lossy()}));
    let answer = w.answer(&reply);
    assert!(answer["ok"] == false && answer["error"].as_str().unwrap().contains("a.pdf"), "{answer}");
    let path = dir.join("another mailbox.pdf");
    let reply = w.ask_own(new_client(), "file.saveAsPdf", json!({"ids": [ids[0]], "path": path.to_string_lossy()}));
    w.frame();
    w.open_another(ids[0]);
    assert_eq!(w.answer(&reply), json!({"ok": false, "error": ANOTHER_MAILBOX}));
    let next = w.ask(new_client(), "mail.list", json!({"folder": "inbox"}));
    assert_eq!(w.answer(&next)["ok"], true);
    assert!(!path.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// What a request leaves to the window, the message selected there, is what the window shows, also
/// while another group of the list is collapsed.
#[test]
fn the_selected_message_is_the_windows() {
    let mut w = window();
    let newest = w.first();
    let mut m = w.app.session.mailbox.message(newest).unwrap().clone();
    (m.id, m.message_id, m.original) = (0, "<long@example.org>".into(), None);
    m.body.text = "A line of the long report.\n".repeat(60_000);
    let long = w.app.session.mailbox.add_message(m).unwrap();
    w.app.session.mailbox_changed();
    w.app.session.print_fallbacks = Some(Vec::new());
    let last = w.app.session.rows().iter().filter_map(|r| r.group.clone()).next_back().unwrap();
    w.app.run("view.collapseGroup", json!({"group": last})).unwrap();
    w.app.run("mail.select", json!({"id": long})).unwrap();
    assert_eq!(w.app.session.reading(), Some(long));
    let get = w.ask(new_client(), "mail.get", json!({}));
    let answer = w.answer(&get);
    assert_eq!(answer["result"]["id"], long, "{:.200}", answer.to_string());
    let print = w.ask(new_client(), "file.print", json!({}));
    assert_eq!(w.answer(&print)["result"]["messages"], 1);
}

/// The gate stands before what is read in the background as before anything else: what it
/// refuses or asks the owner about never starts there. And it stands before the answer: what it
/// wouldn't let run any more by then is not given.
#[test]
fn the_gate_is_asked_before_and_after() {
    let mut w = window();
    let file = std::env::temp_dir().join(format!("mailcraft-queue-{}.mbox", std::process::id()));
    let export = json!({"id": w.app.session.view.folder, "path": file.to_string_lossy()});
    let reply = w.ask(new_client(), "file.exportFolder", export.clone());
    // (In the frame it came up in: what is read apart is answered in a later one.)
    w.frame();
    let refused = reply.try_recv().unwrap();
    assert_eq!(refused["ok"], false, "agents don't name files: {refused}");
    assert!(!file.exists());
    assert!(!crate::agent_gate::runs_now(&w.app, "file.exportFolder", &export, &[]));
    assert!(crate::agent_gate::runs_now(&w.app, "mail.list", &json!({}), &[]));
    let id = w.first();
    assert!(!crate::agent_gate::runs_now(&w.app, "mail.deletePermanently", &json!({"ids": [id]}), &[]));
    // Asked about, as ever; and a list is answered meanwhile.
    let delete = w.ask(new_client(), "mail.deletePermanently", json!({"ids": [id]}));
    let list = w.ask(new_client(), "mail.list", json!({"folder": "inbox"}));
    assert_eq!(w.answer(&list)["ok"], true);
    assert_eq!(w.app.asking.front().map(|a| a.class), Some(Class::Delete));
    assert!(delete.try_recv().is_err());
    crate::agent_gate::answer(&mut w.app, false);
    assert_eq!(w.answer(&delete)["ok"], false);
    assert!(w.app.session.mailbox.message(id).is_some());
    // Allowed when it begins, and not when it is answered: by then only the server's preview of the
    // message is here, which an agent isn't given as the message.
    let mut m = w.app.session.mailbox.message(id).unwrap().clone();
    (m.id, m.message_id, m.original) = (0, "<long@example.org>".into(), None);
    m.server = Some(ServerMessage { id: "AALONG".into(), folder: "inbox".into(), ..Default::default() });
    m.body.text = "A line of the long report.\n".repeat(60_000);
    let long = w.app.session.mailbox.add_message(m).unwrap();
    w.app.session.mailbox_changed();
    let get = json!({"id": long});
    assert!(crate::agent_gate::runs_now(&w.app, "mail.get", &get, &[]));
    let reply = w.ask(new_client(), "mail.get", get.clone());
    w.frame();
    assert_eq!(reply.try_recv(), Err(TryRecvError::Empty), "it is being read");
    let m = w.app.session.mailbox.message_mut(long).unwrap();
    (m.unfetched, m.body.text) = (true, "A preview".into());
    assert!(!crate::agent_gate::runs_now(&w.app, "mail.get", &get, &[]));
    let answer = w.answer(&reply);
    assert!(answer["result"]["notDownloaded"].is_string(), "{answer:.300}");
    assert!(!answer.to_string().contains("A line of the long report"));
}
