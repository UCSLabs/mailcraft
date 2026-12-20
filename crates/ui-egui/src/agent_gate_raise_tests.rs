// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An agent's question isn't hidden behind a window of the system (#2233). The question is drawn
//! in the main window, and a message an agent starts opens in a window of its own that the system
//! still puts over the main window (macOS orders it in front, only without the keyboard). So the
//! main window is asked to come forward once for each question, and no message or appointment
//! window of its own is made while a question is up: it opens once no question is left.
//!
//! Windows of the system here are the real ones egui asks a backend for
//! (`ctx.embed_viewports() == false`): a stand-in backend runs each window's own pass and notes
//! when it is made, as `window_places_show_tests.rs` and `native_window_guard_tests.rs` do. The
//! agent's requests come in through the control channel and run in `logic`, as the host has them.
//! The owner is in another program (the agent's, say): no window of MailCraft has the keyboard,
//! which is when the system acts on the main window's being asked to come forward (egui-winit
//! passes it on only to a window that doesn't have the keyboard).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc::{Receiver, Sender};

use egui::{ViewportCommand, ViewportId};
use mailcraft_engine::Session;
use mailcraft_model::{FolderKind, Id};
use serde_json::{Value, json};

use crate::agent_gate::{WAIT_MS, answer, expire};
use crate::control::ControlRequest;
use crate::windows::Opens;
use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

/// The main window and its windows of the system, with a stand-in backend that makes each.
struct Host {
    ctx: egui::Context,
    app: MailApp,
    /// The control channel the agent's requests come in by.
    control: Sender<ControlRequest>,
    /// The answers the agent is waiting for, kept so that the owner's can reach it.
    answers: Vec<Receiver<Value>>,
    /// The windows of the system the backend has made so far.
    made: Rc<RefCell<Vec<ViewportId>>>,
    /// The main window is minimized (its passes then come from a window of the system on screen,
    /// or from `windows::wake`).
    minimized: bool,
}

/// What one pass of the main window did.
struct Pass {
    /// How many times the main window was asked to come forward.
    raised: usize,
    /// The windows of the system made in it.
    made: usize,
}

fn host() -> Host {
    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    let made: Rc<RefCell<Vec<ViewportId>>> = Rc::default();
    let record = made.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, mut viewport| {
        let this = viewport.ids.this;
        if !record.borrow().contains(&this) {
            record.borrow_mut().push(this);
        }
        let mut input = egui::RawInput { viewport_id: this, ..Default::default() };
        input.viewports.insert(this, egui::ViewportInfo { native_pixels_per_point: Some(1.0), focused: Some(false), ..Default::default() });
        let mut out = ctx.run_ui(input, |ui| (viewport.viewport_ui_cb)(ui));
        out.textures_delta.clear();
    });
    let (control, rx) = std::sync::mpsc::channel();
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default()).with_control(rx);
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let mut host = Host { ctx, app, control, answers: Vec::new(), made, minimized: false };
    // (The first frames only put the fonts in.)
    for _ in 0..3 {
        host.pass();
    }
    host
}

impl Host {
    /// One pass of the main window as eframe runs it: `logic` (where the control channel's
    /// requests run), the monitors for a window about to open, then the frame. The main window
    /// doesn't have the keyboard: the owner is in another program.
    fn pass(&mut self) -> Pass {
        let made = self.made.borrow().len();
        let mut input = egui::RawInput::default();
        let info = egui::ViewportInfo {
            native_pixels_per_point: Some(1.0),
            focused: Some(false),
            minimized: Some(self.minimized),
            occluded: Some(false),
            ..Default::default()
        };
        input.viewports.insert(ViewportId::ROOT, info);
        let app = &mut self.app;
        let mut out = self.ctx.run_ui(input, |ui| {
            app.logic(ui.ctx());
            if app.wants_monitors() {
                app.set_monitors(Vec::new());
            }
            app.ui(ui);
        });
        out.textures_delta.clear();
        let raised =
            out.viewport_output.get(&ViewportId::ROOT).map_or(0, |o| o.commands.iter().filter(|c| matches!(c, ViewportCommand::Focus)).count());
        Pass { raised, made: self.made.borrow().len() - made }
    }

    /// `passes` passes: what they did in all.
    fn passes(&mut self, passes: usize) -> Pass {
        let all: Vec<Pass> = (0..passes).map(|_| self.pass()).collect();
        Pass { raised: all.iter().map(|p| p.raised).sum(), made: all.iter().map(|p| p.made).sum() }
    }

    /// The agent asks for `command` with `params` (allowed nothing in advance), as the MCP bridge
    /// sends it; it runs in the next pass.
    fn agent(&mut self, command: &str, params: Value) {
        let (req, rx) = ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
        self.control.send(req.from_agent(Vec::new())).unwrap();
        self.answers.push(rx);
    }

    /// The answer to the agent's last request, once it has one.
    fn answered(&self) -> Option<Value> {
        self.answers.last().and_then(|rx| rx.try_recv().ok())
    }

    /// The agent starts a message, as the bridge's `send_message` does first: it is to open in a
    /// window of the system, behind the owner's. Its id.
    fn agent_writes(&mut self, subject: &str) -> u64 {
        self.agent("mail.new", json!({"to": "someone@example.org", "subject": subject}));
        let pass = self.pass();
        let answer = self.answered().unwrap_or_default();
        assert_eq!(answer["ok"], true, "{answer}");
        assert_eq!(pass.raised, 0, "starting a message asks nothing");
        let compose = answer["result"]["compose"].as_u64().unwrap_or_else(|| panic!("no message was started: {answer}"));
        let window = crate::windows::inspect(&self.app).as_array().into_iter().flatten().find(|w| w["compose"] == compose).cloned();
        let window = window.unwrap_or_else(|| panic!("message {compose} has no window"));
        assert_eq!((&window["embedded"], &window["behind"]), (&json!(false), &json!(true)), "{window}");
        compose
    }

    /// A message of the mailbox that isn't a draft.
    fn received(&self) -> Id {
        self.app.session.mailbox.messages.values().find(|m| !m.draft).map(|m| m.id).unwrap()
    }

    /// The messages in Outbox or Sent with `subject`.
    fn sent(&self, subject: &str) -> usize {
        let mailbox = &self.app.session.mailbox;
        let out: Vec<Id> = mailbox.folders.iter().filter(|f| matches!(f.kind, FolderKind::Outbox | FolderKind::Sent)).map(|f| f.id).collect();
        mailbox.messages.values().filter(|m| out.contains(&m.folder) && m.subject == subject).count()
    }
}

/// The agent's message is in its window of the system, over the main window, when it asks to
/// send it: the main window, where the question is, is asked to come forward for the question,
/// once. A second question waits behind the first, and has the main window asked forward once
/// more when it comes up.
#[test]
fn the_main_window_comes_forward_once_for_each_question() {
    let mut h = host();
    let compose = h.agent_writes("Re: Invoice");
    let before = h.passes(3);
    assert_eq!((before.made, before.raised), (1, 0), "the agent's message is in a window of the system, and nothing is asked yet");

    h.agent("compose.send", json!({"compose": compose}));
    let asked = h.pass();
    assert_eq!(h.app.asking.len(), 1, "the send waits for the owner");
    assert_eq!(asked.raised, 1, "the main window, where the question is, is asked to come forward when it comes up");
    assert_eq!(h.passes(5).raised, 0, "and only once while it is up");

    // A second question waits behind the first: it brings nothing forward yet.
    let message = h.received();
    h.agent("mail.deletePermanently", json!({"ids": [message]}));
    assert_eq!(h.passes(3).raised, 0);
    assert_eq!(h.app.asking.len(), 2, "deleting for good waits for the owner too: {:?}", h.answered());

    // The owner says no to the first: the second comes up, and the main window is asked forward for it.
    answer(&mut h.app, false);
    assert_eq!(h.passes(5).raised, 1, "once for the question that came up next");
    answer(&mut h.app, false);
    assert!(h.app.asking.is_empty());
    assert_eq!(h.passes(5).raised, 0, "nothing is asked any more");
}

/// The issue's steps: the bridge's `send_message` starts the message and asks to send it straight
/// after, so the question can come up in the pass that would make the message's window (it waits
/// a pass for the host's monitors). That window, which the system would put over the question, is
/// not made while the question is up; it opens once the owner has said no.
#[test]
fn the_agents_message_doesnt_open_over_its_question() {
    let mut h = host();
    let compose = h.agent_writes("Re: Invoice");
    h.agent("compose.send", json!({"compose": compose}));
    let asked = h.pass();
    assert_eq!(h.app.asking.len(), 1, "the send waits for the owner");
    assert_eq!(asked.made, 0, "no window of the system is made over the question");
    assert_eq!(asked.raised, 1, "the main window is asked to come forward for the question");
    let up = h.passes(5);
    assert_eq!((up.made, up.raised), (0, 0), "nor while it is up: the agent's message, which was to stay behind, brings nothing forward");

    answer(&mut h.app, false);
    assert_eq!(h.answered().unwrap_or_default()["ok"], false, "the owner said no");
    let after = h.passes(3);
    assert_eq!((after.made, after.raised), (1, 0), "once answered, the message's window opens");
}

/// The issue's steps, and the owner says yes: the message whose window waited goes, and its
/// window, with nothing left to show, is never made. The wait doesn't change the windows the
/// question was asked with (which would make the yes do nothing).
#[test]
fn the_owners_yes_sends_the_agents_message_whose_window_waited() {
    let mut h = host();
    let compose = h.agent_writes("Re: Invoice");
    h.agent("compose.send", json!({"compose": compose}));
    assert_eq!(h.pass().made, 0);
    assert_eq!(h.passes(3).made, 0);
    assert_eq!(h.app.asking.len(), 1, "the send waits for the owner");
    assert_eq!(h.sent("Re: Invoice"), 0);

    answer(&mut h.app, true);
    let answered = h.answered().unwrap_or_default();
    assert_eq!(answered["ok"], true, "the owner's yes sends it: {answered}");
    assert_eq!(h.sent("Re: Invoice"), 1, "the message went");
    assert_eq!(h.passes(3).made, 0, "and its window, with nothing left to show, isn't made");
    assert!(h.app.windows.of_compose(compose).is_none(), "nor kept waiting");
}

/// What an agent opens while its question is up waits too: another message, as a second
/// `send_message` starts one, and a message in a window of its own. The system would put either
/// over the main window and the question. The message the agent opened, which would have come to
/// the front with the keyboard, has the main window, with the question, asked forward in its
/// stead; the agent's message, which was to stay behind, doesn't.
#[test]
fn windows_an_agent_opens_while_its_question_is_up_wait_for_the_answer() {
    let mut h = host();
    let compose = h.agent_writes("Re: Invoice");
    assert_eq!(h.passes(3).made, 1);
    h.agent("compose.send", json!({"compose": compose}));
    assert_eq!(h.passes(3).raised, 1);
    assert_eq!(h.app.asking.len(), 1, "the question is up");

    h.agent("mail.new", json!({"to": "someone@example.org", "subject": "Second"}));
    let started = h.pass();
    assert_eq!((started.made, started.raised), (0, 0), "the agent's second message waits, behind");
    assert_eq!(h.answered().unwrap_or_default()["ok"], true, "questions don't hold back what needs no answer");
    let read = h.received();
    h.agent("ui.openWindow", json!({"message": read}));
    let up = h.passes(5);
    assert_eq!(h.answered().unwrap_or_default()["ok"], true);
    assert_eq!(crate::windows::inspect(&h.app).as_array().map_or(0, Vec::len), 3, "both are open, waiting");
    assert_eq!((up.made, up.raised), (0, 1), "neither is made over the question; the main window is asked forward once, for the message");
    assert_eq!(h.app.asking.len(), 1, "the question is still up");

    answer(&mut h.app, false);
    let after = h.passes(3);
    assert_eq!((after.made, after.raised), (2, 0), "once answered, both open");
}

/// The owner, in a message's window while an agent's question is up, starts a Reply there: its
/// window, which would have come to the front with the keyboard over the main window, waits too,
/// and the main window, with the question, is asked to come forward in its stead, once, so the
/// owner sees why the Reply doesn't open.
#[test]
fn a_reply_the_owner_starts_while_a_question_is_up_brings_the_question_forward() {
    let mut h = host();
    let read = h.received();
    h.app.run("ui.openWindow", json!({"message": read})).unwrap();
    assert_eq!(h.passes(3).made, 1, "the owner has the message in a window of its own");
    let window = h.app.windows.of_message(read).unwrap();
    let other = h.app.session.mailbox.messages.values().find(|m| !m.draft && m.id != read).map(|m| m.id).unwrap();
    h.agent("mail.deletePermanently", json!({"ids": [other]}));
    assert_eq!(h.pass().raised, 1, "the question comes up");
    assert_eq!(h.passes(3).raised, 0);

    // As the message's window has its Reply button do.
    h.app.windows.place = Some(Opens::Window { behind: false });
    let replied = h.app.run("mail.reply", json!({"id": read, "window": window}));
    h.app.windows.place = None;
    let compose = replied.unwrap()["compose"].as_u64().unwrap();
    assert!(h.app.windows.of_compose(compose).is_some(), "the Reply is to open in a window of its own");
    let waiting = h.passes(5);
    assert_eq!((waiting.made, waiting.raised), (0, 1), "it waits, and the main window is asked forward once in its stead");
    assert_eq!(h.app.asking.len(), 1);

    answer(&mut h.app, false);
    let after = h.passes(3);
    assert_eq!((after.made, after.raised), (1, 0), "once answered, the Reply opens");
}

/// The owner has a message in a window of its own, and a question is up, about deleting another
/// message for good. The owner starts a Reply in the message's window: it waits, and the main
/// window, with the question, is asked to come forward in its stead, once. While the Reply waits,
/// a second question comes up, about deleting a third message. Also a time after the first
/// question was asked and before the second was (the clock moves on between them): each runs out
/// 50 s after it was asked.
fn a_reply_behind_two_questions() -> (Host, f64) {
    let mut h = host();
    let read = h.received();
    h.app.run("ui.openWindow", json!({"message": read})).unwrap();
    assert_eq!(h.passes(3).made, 1, "the owner has the message in a window of its own");
    let window = h.app.windows.of_message(read).unwrap();
    let others: Vec<Id> = h.app.session.mailbox.messages.values().filter(|m| !m.draft && m.id != read).map(|m| m.id).take(2).collect();
    let [first, second] = others[..] else { panic!("the mailbox has two other messages: {others:?}") };
    h.agent("mail.deletePermanently", json!({"ids": [first]}));
    assert_eq!(h.pass().raised, 1, "the first question comes up");
    let between = crate::now_ms();
    while crate::now_ms() <= between {
        std::hint::spin_loop();
    }

    // As the message's window has its Reply button do.
    h.app.windows.place = Some(Opens::Window { behind: false });
    let replied = h.app.run("mail.reply", json!({"id": read, "window": window}));
    h.app.windows.place = None;
    let compose = replied.unwrap()["compose"].as_u64().unwrap();
    assert!(h.app.windows.of_compose(compose).is_some(), "the Reply is to open in a window of its own");
    let waiting = h.passes(5);
    assert_eq!((waiting.made, waiting.raised), (0, 1), "it waits, and the main window is asked forward once in its stead");

    // The second question comes up after the Reply began to wait.
    h.agent("mail.deletePermanently", json!({"ids": [second]}));
    let more = h.passes(3);
    assert_eq!((more.made, more.raised), (0, 0), "the second waits behind the first, and the Reply still waits");
    assert_eq!(h.app.asking.len(), 2, "both are up: {:?}", h.answered());
    (h, between)
}

/// A Reply the owner starts while a question is up waits until no question is left, the one that
/// came up while it waited too: it would otherwise cover that one, which comes forward as the
/// first is answered.
#[test]
fn a_reply_the_owner_starts_waits_for_every_question_left() {
    let (mut h, _) = a_reply_behind_two_questions();

    answer(&mut h.app, false);
    assert_eq!(h.app.asking.len(), 1, "the second question is up");
    let next = h.passes(5);
    assert_eq!((next.made, next.raised), (0, 1), "the Reply still waits; the main window is asked forward for the second question");

    answer(&mut h.app, false);
    assert!(h.app.asking.is_empty());
    let after = h.passes(3);
    assert_eq!((after.made, after.raised), (1, 0), "once no question is left, the Reply opens");
}

/// The first question runs out 50 s after it was asked, the second later: the Reply still waits,
/// for the second.
#[test]
fn a_reply_the_owner_starts_waits_when_the_first_question_runs_out() {
    let (mut h, between) = a_reply_behind_two_questions();

    expire(&mut h.app, between + WAIT_MS);
    let first = h.answers[0].try_recv().unwrap_or_default();
    assert!(first["error"].as_str().unwrap_or_default().contains("in time"), "the first ran out: {first}");
    assert_eq!(h.app.asking.len(), 1, "the second is still up");
    assert!(h.answered().is_none(), "and still waits for the owner");
    let next = h.passes(5);
    assert_eq!((next.made, next.raised), (0, 1), "the Reply still waits; the main window is asked forward for the second question");

    answer(&mut h.app, false);
    let after = h.passes(3);
    assert_eq!((after.made, after.raised), (1, 0), "once no question is left, the Reply opens");
}

/// A question that comes up while the main window is minimized: the system brings forward no
/// minimized window, so the main window is asked once it is back on screen, not before (the one
/// time isn't spent on nothing).
#[test]
fn the_main_window_is_asked_forward_once_it_is_back_on_screen() {
    let mut h = host();
    h.minimized = true;
    let message = h.received();
    h.agent("mail.deletePermanently", json!({"ids": [message]}));
    assert_eq!(h.passes(5).raised, 0, "not while it is minimized");
    assert_eq!(h.app.asking.len(), 1, "the question is up");

    h.minimized = false;
    assert_eq!(h.pass().raised, 1, "once it is back");
    assert_eq!(h.passes(5).raised, 0, "and only once");
}
