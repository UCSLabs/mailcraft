// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An agent's question isn't hidden behind a window of the system (#2233). The question is drawn
//! in the main window, and a message an agent starts opens in a window of its own that the system
//! still puts over the main window (macOS orders it in front, only without the keyboard). So the
//! main window is asked to come forward once for each question, and no message or appointment
//! window of its own is made while a question is up: it opens once no question is left. Only an
//! appointment's window with a save or a send to do, or that keeps MailCraft from quitting, is
//! made at once.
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
use std::sync::{Arc, Mutex};

use egui::{ViewportCommand, ViewportId};
use mailcraft_engine::Session;
use mailcraft_engine::agent::Class;
use mailcraft_model::{FolderKind, Id};
use serde_json::{Value, json};

use crate::agent_gate::{LAST_MS, LEAST_MS, WAIT_MS, answer, expire};
use crate::control::ControlRequest;
use crate::windows::Opens;
use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

/// What `ui.openWindow` opens a new meeting's window with.
fn meeting() -> Value {
    json!({"new": "meeting", "title": "Planning", "start": "2026-10-16T09:00", "attendees": "maya@lumen.example"})
}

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
    /// The frames the main window asked for since [`Host::unseen`] last began, each in ms from
    /// when it was asked for.
    asked_for: Arc<Mutex<Vec<f64>>>,
}

/// What one pass of the main window did.
struct Pass {
    /// How many times the main window was asked to come forward.
    raised: usize,
    /// The windows of the system made in it.
    made: usize,
    /// How many times the taskbar was asked to have the owner come to a question.
    attention: usize,
    /// The window asked to come forward last, in the order the backend carries it out (eframe goes
    /// through `viewport_output` as it is).
    front: Option<ViewportId>,
}

/// A [`Host`], with the clock questions run out by stopped where it is (`crate::stop_clock`): it
/// goes on only as the test moves it.
fn host() -> Host {
    crate::stop_clock();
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
    let asked_for: Arc<Mutex<Vec<f64>>> = Arc::default();
    let frames = asked_for.clone();
    ctx.set_repaint_observer(move |asked| {
        if asked.viewport_id == ViewportId::ROOT {
            frames.lock().unwrap().push(asked.delay.as_secs_f64() * 1000.0);
        }
    });
    let (control, rx) = std::sync::mpsc::channel();
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default()).with_control(rx);
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    let mut host = Host { ctx, app, control, answers: Vec::new(), made, minimized: false, asked_for };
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
        let focus: fn(&&ViewportCommand) -> bool = |c| matches!(c, ViewportCommand::Focus);
        let count =
            |of: fn(&&ViewportCommand) -> bool| out.viewport_output.get(&ViewportId::ROOT).map_or(0, |o| o.commands.iter().filter(of).count());
        let (raised, attention) = (count(focus), count(|c| matches!(c, ViewportCommand::RequestUserAttention(egui::UserAttentionType::Critical))));
        let front = out.viewport_output.iter().rfind(|(_, o)| o.commands.iter().any(|c| focus(&c))).map(|(id, _)| *id);
        Pass { raised, made: self.made.borrow().len() - made, attention, front }
    }

    /// The main window's `logic` alone, as eframe runs it while nothing of MailCraft's is on
    /// screen (the main window minimized, in the tray or covered, and no window of its own): the
    /// frame that draws the question (`agent_gate::show`) doesn't run. The frames it asked for,
    /// each in ms from then.
    fn unseen(&mut self) -> Vec<f64> {
        self.logic_alone().0
    }

    /// [`Host::unseen`], and how many times the main window was asked to come forward in it.
    fn logic_alone(&mut self) -> (Vec<f64>, usize) {
        let mut input = egui::RawInput::default();
        let info = egui::ViewportInfo {
            native_pixels_per_point: Some(1.0),
            focused: Some(false),
            minimized: Some(self.minimized),
            occluded: Some(!self.minimized),
            ..Default::default()
        };
        input.viewports.insert(ViewportId::ROOT, info);
        self.asked_for.lock().unwrap().clear();
        let app = &mut self.app;
        let out = self.ctx.run_logic(&input, |ctx| app.logic(ctx));
        let asked = out.viewport_commands.get(&ViewportId::ROOT).map_or(0, |c| c.iter().filter(|c| matches!(c, ViewportCommand::Focus)).count());
        (std::mem::take(&mut *self.asked_for.lock().unwrap()), asked)
    }

    /// `passes` passes: what they did in all.
    fn passes(&mut self, passes: usize) -> Pass {
        let all: Vec<Pass> = (0..passes).map(|_| self.pass()).collect();
        let front = all.iter().rev().find_map(|p| p.front);
        let sum = |of: fn(&Pass) -> usize| all.iter().map(of).sum::<usize>();
        Pass { raised: sum(|p| p.raised), made: sum(|p| p.made), attention: sum(|p| p.attention), front }
    }

    /// The agent asks for `command` with `params` (allowed nothing in advance), as the MCP bridge
    /// sends it; it runs in the next pass.
    fn agent(&mut self, command: &str, params: Value) {
        self.agent_before(command, params, 0.0);
    }

    /// [`Host::agent`], the request made `ago` ms before it is handed over: the window takes it
    /// in late, as one that was busy would.
    fn agent_before(&mut self, command: &str, params: Value, ago: f64) {
        let (mut req, rx) = ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
        req.made -= ago;
        self.control.send(req.from_agent(Vec::new())).unwrap();
        self.answers.push(rx);
    }

    /// The answer to the agent's last request, once it has one.
    fn answered(&self) -> Option<Value> {
        self.answers.last().and_then(|rx| rx.try_recv().ok())
    }

    /// `command` with `params` from the owner's own script, or from an agent allowed to send in
    /// advance: the answer it gets at once, if any. While the main window is minimized nothing is
    /// drawn, only its `logic` runs.
    fn call(&mut self, agent: bool, command: &str, params: Value) -> Option<Value> {
        self.post(agent, command, params);
        if self.minimized {
            self.unseen();
        } else {
            self.pass();
        }
        self.answered()
    }

    /// [`Host::call`]'s request, which runs in the next frame.
    fn post(&mut self, agent: bool, command: &str, params: Value) {
        let (req, rx) = ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
        self.control.send(if agent { req.from_agent(vec![Class::Send]) } else { req }).unwrap();
        self.answers.push(rx);
    }

    /// An agent's question, about deleting a message for good, is up.
    fn question(&mut self) {
        let message = self.received();
        self.agent("mail.deletePermanently", json!({"ids": [message]}));
        assert_eq!((self.passes(3).raised, self.app.asking.len()), (1, 1), "the question is up");
    }

    /// `ui.openWindow` with `params`: the number of the window it opened.
    fn opened(&mut self, agent: bool, params: Value) -> u64 {
        let opened = self.call(agent, "ui.openWindow", params).unwrap();
        opened["result"]["window"].as_u64().unwrap_or_else(|| panic!("no window was opened: {opened}"))
    }

    /// A new meeting, "Planning", in a window of its own that is told to send it and isn't drawn
    /// yet. Its number.
    fn meeting_told_to_send(&mut self, agent: bool) -> u64 {
        let window = self.opened(agent, meeting());
        let told = self.call(agent, "ui.eventWindow", json!({"window": window, "do": "send"})).unwrap();
        assert_eq!((&told["ok"], self.meetings()), (&json!(true), 0), "told to send, and not drawn yet: {told}");
        window
    }

    /// How many meetings [`Host::meeting_told_to_send`] made.
    fn meetings(&self) -> usize {
        self.app.session.mailbox.events.values().filter(|e| e.title == "Planning").count()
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

/// The calendar in a window of its own (#287) waits too, whether an agent or the owner opens it, and
/// the main window, with the question, is asked forward in its stead.
#[test]
fn a_calendar_window_waits_for_the_question_too() {
    for agent in [true, false] {
        let mut h = host();
        h.question();
        h.post(agent, "view.newWindow", json!({"module": "calendar"}));
        let up = h.passes(5);
        assert_eq!(h.answered().unwrap_or_default()["ok"], true, "agent: {agent}");
        assert_eq!((up.made, up.raised), (0, 1), "it isn't made over the question (agent: {agent})");
        assert_eq!(h.app.asking.len(), 1);

        answer(&mut h.app, false);
        let after = h.passes(3);
        assert_eq!((after.made, after.raised), (1, 0), "once answered, it opens (agent: {agent})");
    }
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
/// a second question comes up, about deleting a third message. Also when the first question was
/// asked, on the clock questions run out by, stopped in [`host`]: it moves on a millisecond before
/// the second is asked. The first runs out 50 s after it was asked, and the second, which comes up
/// then with a moment left, has more ([`crate::agent_gate::LEAST_MS`]).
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
    let first_asked = crate::control::clock_ms();
    crate::move_clocks(0.0, 1.0);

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
    (h, first_asked)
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
    let (mut h, first_asked) = a_reply_behind_two_questions();

    expire(&mut h.app, first_asked + WAIT_MS);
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

/// The first question runs out, and the second, asked a moment after it, comes up with a moment
/// left: it has more time once it comes up, and the Reply waits through it. It opens once the
/// second has run out too, ten seconds after it came up at the latest.
#[test]
fn a_reply_the_owner_starts_waits_for_a_question_given_more_time() {
    let (mut h, first_asked) = a_reply_behind_two_questions();

    expire(&mut h.app, first_asked + WAIT_MS);
    let first = h.answers[0].try_recv().unwrap_or_default();
    assert!(first["error"].as_str().unwrap_or_default().contains("in time"), "the first ran out: {first}");
    expire(&mut h.app, first_asked + WAIT_MS + 4_000.0);
    assert_eq!(h.app.asking.len(), 1, "four seconds after it came up, the second is still up");
    assert!(h.answered().is_none(), "and still waits for the owner");
    let next = h.passes(5);
    assert_eq!((next.made, next.raised), (0, 1), "the Reply still waits; the main window is asked forward for the second question");

    expire(&mut h.app, first_asked + WAIT_MS + LEAST_MS);
    let second = h.answered().unwrap_or_default();
    assert!(second["error"].as_str().unwrap_or_default().contains("in time"), "the second ran out: {second}");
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

/// A request the window takes in 55 seconds or more after it was made (a window busy that long):
/// its question has run out by then ([`crate::agent_gate::LAST_MS`]), and the agent is told so at
/// once. The main window isn't asked forward for it: it would take the keyboard with no question
/// on it, and keys meant for where the owner was would go to its own shortcuts. Nor does the
/// taskbar ask for the owner, as it does for a question that is up.
#[test]
fn a_request_taken_in_too_late_brings_nothing_forward() {
    let mut h = host();
    let message = h.received();
    h.agent_before("mail.deletePermanently", json!({"ids": [message]}), LAST_MS + 1_000.0);
    let pass = h.pass();
    let answer = h.answered().unwrap_or_default();
    assert_eq!(answer["reason"], "ownerSilent", "it has run out: {answer}");
    assert_eq!((pass.raised, pass.attention, h.app.asking.len()), (0, 0, 0), "nothing is asked forward, and no question is up");

    h.agent("mail.deletePermanently", json!({"ids": [message]}));
    let pass = h.passes(3);
    assert_eq!((pass.raised, pass.attention, h.app.asking.len()), (1, 1, 1), "one taken in at once is up, and asks for the owner");
}

/// The main window is minimized, and no window of its own is on screen: eframe runs its `logic`
/// alone, and not the frame that draws the question ([`crate::agent_gate::show`]), until one is
/// back. A question still runs out in time, and the agent is told, five seconds before the control
/// channel stops waiting ([`crate::agent_gate::LAST_MS`]), not a "timeout" when the main window
/// is back: one the window took in too late is a no at once, and for one asked now a frame is
/// asked for when it runs out, 50 seconds on (eframe runs `logic` for it with nothing on screen).
#[test]
fn a_question_runs_out_while_the_main_window_isnt_drawn() {
    let mut h = host();
    h.minimized = true;
    let message = h.received();
    h.agent_before("mail.deletePermanently", json!({"ids": [message]}), LAST_MS + 1_000.0);
    h.unseen();
    let answer = h.answered().unwrap_or_default();
    assert_eq!(answer["reason"], "ownerSilent", "taken in too late, it has run out: {answer}");
    assert!(h.app.asking.is_empty());

    h.agent("mail.deletePermanently", json!({"ids": [message]}));
    let asked = h.unseen();
    assert_eq!(h.app.asking.len(), 1, "asked now, it waits for the owner: {:?}", h.answered());
    assert!(asked.iter().any(|ms| (ms - WAIT_MS).abs() < 1e-3), "a frame is asked for when it runs out, 50 seconds on: {asked:?}");
}

/// Another program's window covers all of the main window, and no window of its own is on screen:
/// eframe runs its `logic` alone (macOS and X11 tell it so). The main window is asked to come
/// forward from there, once for each question, and for one that came up while it was minimized once
/// it is only covered. Drawn, it is asked as it is for any question.
#[test]
fn a_covered_main_window_comes_forward_for_each_question() {
    let mut h = host();
    let message = h.received();
    h.minimized = true;
    h.agent("mail.deletePermanently", json!({"ids": [message]}));
    assert_eq!((h.logic_alone().1, h.app.asking.len()), (0, 1), "minimized, it would stay where it is");
    h.minimized = false;
    assert_eq!(h.logic_alone().1, 1, "covered, it is asked to come forward");
    h.agent("mail.deletePermanently", json!({"ids": [message]}));
    assert_eq!((h.logic_alone().1, h.logic_alone().1, h.app.asking.len()), (0, 0, 2), "once, and not for a question that waits");

    answer(&mut h.app, false);
    assert_eq!((h.logic_alone().1, h.logic_alone().1), (1, 0), "once for the next question");
    assert_eq!(h.passes(3).raised, 1, "and when it is drawn");
    assert_eq!(h.logic_alone().1, 0, "covered again after that, it stays where the owner put it");
}

/// A new meeting's window is told to send, and isn't made yet: the main window is minimized. Until
/// it is drawn, and takes the send up, it takes no other `do`, doesn't open its recurrence dialog
/// and isn't closed: answered `ok`, each of these would lose the send. What it shows can still be
/// asked for.
#[test]
fn a_meetings_window_told_to_send_keeps_the_send_until_it_is_drawn() {
    let mut h = host();
    h.minimized = true;
    let window = h.meeting_told_to_send(false);
    let refused = [
        ("ui.eventWindow", json!({"window": window, "do": "save"})),
        ("ui.eventWindow", json!({"window": window, "do": "close"})),
        ("ui.eventWindow", json!({"window": window, "recurrence": true})),
        ("ui.closeWindow", json!({"window": window})),
        ("ui.closeWindow", json!({"all": true})),
    ]
    .map(|(command, params)| h.call(false, command, params).unwrap());
    let shown = h.call(false, "ui.eventWindow", json!({"window": window})).unwrap();

    h.minimized = false;
    h.passes(5);
    assert_eq!((h.meetings(), h.app.windows.len()), (1, 0), "once drawn, it makes the meeting and closes");
    for said in refused {
        assert!(said["error"].as_str().unwrap_or_default().contains("still has a save or a send to do"), "{said}");
    }
    assert_eq!((&shown["result"]["window"], &shown["result"]["pending"]), (&json!(window), &json!("send")), "{shown}");
}

/// The same with a question up and the main window on screen: the meeting's window, which waited
/// for the question, doesn't once it is told to send. It is made at once, sends and closes in one
/// frame, so nothing is to come forward, and an owner who quits then loses nothing. Another `do`
/// before that frame is refused.
#[test]
fn a_meetings_window_told_to_send_doesnt_wait_for_a_question() {
    let mut h = host();
    h.question();
    let window = h.opened(true, meeting());
    assert_eq!(h.passes(3).made, 0, "with nothing to do, it waits");

    h.post(true, "ui.eventWindow", json!({"window": window, "do": "send"}));
    h.post(true, "ui.eventWindow", json!({"window": window, "do": "close"}));
    let told = h.pass();
    let quits = h.app.close_requested();
    let closed = h.answered().unwrap();
    assert_eq!((quits, h.meetings()), (true, 1), "the meeting is made: {closed}");
    assert!(closed["error"].as_str().unwrap_or_default().contains("still has a save or a send to do"), "{closed}");
    assert_eq!((told.made, h.app.windows.len()), (1, 0), "its window was made for that, and closed");
    assert_eq!((told.raised, h.passes(3).raised), (0, 0), "nothing is over the question");
    assert_eq!(h.app.asking.len(), 1, "which is still up");
}

/// A window told to save, or to send what can't be sent, stays open, made over the question: the
/// main window, with the question, is asked to come forward again, once, after the window.
#[test]
fn a_window_that_saves_over_a_question_brings_the_question_forward() {
    for (fields, action, saved) in [(meeting(), "save", 1), (json!({"new": "meeting"}), "send", 0)] {
        let mut h = host();
        h.question();
        let window = h.opened(true, fields);
        h.passes(3);
        h.post(true, "ui.eventWindow", json!({"window": window, "do": action}));
        let told = h.pass();
        assert_eq!((told.made, h.app.windows.len(), h.meetings()), (1, 1, saved), "{action}: made at once, and still open: {:?}", h.answered());
        assert_eq!((told.raised, told.front), (1, Some(ViewportId::ROOT)), "{action}: the main window is the last asked forward");
        assert_eq!((h.passes(3).raised, h.app.asking.len()), (0, 1), "{action}: once, and the question is still up");
    }
}

/// An appointment's window told to save, and not drawn yet (the main window is minimized), takes
/// no other time that somebody proposed: the save would store that one, though whoever asked for
/// it saw another. It is refused to an agent, whose proposal nothing else stops while the window
/// has no changes, and to the owner's script. Opening the window again without one is not.
#[test]
fn a_window_told_to_save_takes_no_other_time_until_it_is_drawn() {
    for (first, agent) in [(None, true), (Some("2026-10-17T09:00"), false)] {
        let mut h = host();
        let made = h.call(false, "calendar.new", json!({"title": "Planning", "start": "2026-10-16T09:00", "end": "2026-10-16T10:00"})).unwrap();
        let event = made["result"]["id"].as_u64().unwrap_or_else(|| panic!("no appointment was made: {made}"));
        let proposed = |start: &str| json!({"event": event, "proposed": {"start": start, "end": start.replace("T09", "T10")}});
        h.minimized = true;
        let window = h.opened(true, first.map_or(json!({"event": event}), proposed));
        assert_eq!(h.call(true, "ui.eventWindow", json!({"window": window, "do": "saveAndClose"})).unwrap()["ok"], true);
        let other = h.call(agent, "ui.openWindow", proposed("2026-10-18T09:00")).unwrap();
        assert_eq!(h.opened(agent, json!({"event": event})), window);

        h.minimized = false;
        h.passes(5);
        let start = h.app.session.mailbox.event(event).unwrap().start.iso();
        assert!(start.starts_with(first.unwrap_or("2026-10-16T09:00")), "saved as it was when it was told to save, not at {start}");
        assert_eq!(h.app.windows.len(), 0);
        assert!(other["error"].as_str().unwrap_or_default().contains("still has a save or a send to do"), "{other}");
    }
}

/// The owner quits while a question is up, and MailCraft waits for two appointments' windows that
/// wait for that question: one has changes that aren't saved (another time an agent proposed), the
/// other its recurrence dialog open. Both are made, the first to ask about its changes. The main
/// window isn't asked forward over them, and a message's window that waits still does. An agent
/// that closes the first or opens that dialog, which needs nobody's yes, brings no window over the
/// question.
#[test]
fn quitting_makes_only_the_windows_it_waits_for() {
    let mut h = host();
    let made = h.call(false, "calendar.new", json!({"title": "Planning", "start": "2026-10-16T09:00", "end": "2026-10-16T10:00"})).unwrap();
    h.question();
    let read = h.received();
    h.opened(true, json!({"message": read}));
    let proposed = json!({"start": "2026-10-17T09:00", "end": "2026-10-17T10:00"});
    let window = h.opened(true, json!({"event": made["result"]["id"], "proposed": proposed}));
    let closed = h.call(true, "ui.eventWindow", json!({"window": window, "do": "close"})).unwrap();
    assert_eq!(closed["result"]["asking"], true, "{closed}");
    let recurring = h.opened(true, meeting());
    let dialog = h.call(true, "ui.eventWindow", json!({"window": recurring, "recurrence": true})).unwrap();
    assert_eq!(dialog["result"]["recurrence"], true, "{dialog}");
    assert_eq!((h.passes(3).made, h.made.borrow().len()), (0, 0), "none is made over the question");

    assert!(!h.app.close_requested(), "MailCraft waits for the owner's answer about the changes");
    let quits = h.passes(3);
    assert_eq!((quits.made, quits.raised), (2, 0), "both are made, and the main window isn't asked forward over them");
    assert!(h.app.hit.rect("unsavedDiscard", window).is_some(), "the first asks about its changes");
    assert_eq!((h.app.windows.len(), h.app.asking.len()), (3, 1), "the message's window and the question are still there");
}

/// A window with its recurrence dialog open takes no save and no send, so neither is answered
/// `ok`: not with the dialog already open, nor opened by the same call. With the dialog closed
/// by the call, the meeting is sent.
#[test]
fn a_meetings_window_isnt_told_to_send_with_its_recurrence_dialog_open() {
    let mut h = host();
    h.minimized = true;
    let window = h.opened(false, meeting());
    let tell = |h: &mut Host, mut params: Value| {
        params["window"] = json!(window);
        h.call(false, "ui.eventWindow", params).unwrap()
    };
    let same_call = tell(&mut h, json!({"do": "send", "recurrence": true}));
    let shown = tell(&mut h, json!({}));
    assert_eq!(shown["result"]["recurrence"], false, "nothing was done: {shown}");
    assert_eq!(tell(&mut h, json!({"recurrence": true}))["result"]["recurrence"], true);
    let already_open = tell(&mut h, json!({"do": "saveAndClose"}));
    for said in [same_call, already_open] {
        assert!(said["error"].as_str().unwrap_or_default().contains("while its recurrence dialog is open"), "{said}");
    }
    assert_eq!(tell(&mut h, json!({"do": "send", "recurrence": false}))["ok"], true);

    h.minimized = false;
    h.passes(5);
    assert_eq!((h.meetings(), h.app.windows.len()), (1, 0));
}

/// One agent, allowed to send in advance, with the main window minimized: it has a meeting's
/// window send, then asks to close that window, which is the owner's to allow. Once the main
/// window is on screen again, the window makes the meeting and closes, the question still up: the
/// owner's yes finds the window gone, and loses nothing.
#[test]
fn the_owners_yes_to_closing_a_meetings_window_doesnt_lose_its_send() {
    let mut h = host();
    h.minimized = true;
    let window = h.meeting_told_to_send(true);
    assert_eq!(h.call(true, "ui.closeWindow", json!({"window": window})), None, "closing it waits for the owner");
    assert_eq!(h.app.asking.len(), 1);

    h.minimized = false;
    h.passes(5);
    assert_eq!((h.meetings(), h.app.windows.len(), h.app.asking.len()), (1, 0, 1), "the meeting is made with the question up");
    answer(&mut h.app, true);
    h.passes(5);
    assert_eq!((h.meetings(), h.app.windows.len()), (1, 0), "{:?}", h.answered());
}
