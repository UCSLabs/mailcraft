// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The assistant's panel: the owner asks in plain words, typed or spoken, and a language model
//! they chose carries it out with MailCraft's commands ([`mailcraft_assistant`]).
//!
//! It is off until the owner turns it on, on a page that says what goes to the provider. What it
//! runs comes as an agent's requests do ([`ControlRequest::agent`], allowed nothing in advance),
//! through [`crate::agent_gate`]: sending, deleting for good and changing accounts or settings
//! are asked in the window, and only the owner's click says yes, never a spoken one.
//!
//! The key is kept in the system's credential store under the server it is for, never in
//! `ui.json`. A recording is made only between two clicks on the microphone, and is let go of
//! once it is written down.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};

use egui::{Align, Key, Layout, Margin, RichText, Sense, Stroke, TextEdit, Ui, vec2};
use mailcraft_assistant::{Action, Config, Endpoint, Event, Failure, PRESETS, PlanLine, Secret};
use serde_json::{Value, json};

use crate::theme::{Tokens, medium, regular, semibold};
use crate::widgets::{icon_button, plain_button, primary_button};
use crate::{ControlRequest, MailApp, i18n};

/// What the owner said.
pub enum Said {
    Text(String),
    /// A WAV file.
    Voice(Vec<u8>),
}

/// One request, for the host to carry out on a thread of its own.
pub struct Job {
    pub to: Endpoint,
    pub said: Said,
    /// What the window shows, for the model.
    pub context: String,
    /// The conversation so far; the host adds to it.
    pub history: Arc<Mutex<Vec<Value>>>,
    /// The way to the window: the host marks each request as an agent's.
    pub requests: Sender<ControlRequest>,
    pub events: Sender<Event>,
    /// The owner's answer to each plan, in turn.
    pub answers: Receiver<bool>,
    pub stop: Arc<AtomicBool>,
}

/// A recording under way.
pub trait Recording {
    /// How loud it is now, 0 to 1.
    fn level(&self) -> f32;
    /// Why the microphone can't be used, once that is known.
    fn trouble(&self) -> Option<String>;
    /// End it: the WAV file, or `None` when nothing was said.
    fn finish(self: Box<Self>) -> Receiver<Option<Vec<u8>>>;
}

/// What the host does for the assistant. Each call returns at once.
pub struct Host {
    pub run: Box<dyn Fn(Job)>,
    /// Listen to the microphone; absent where the host has none.
    pub record: Option<Box<dyn Fn() -> Box<dyn Recording>>>,
    /// The models a provider has.
    pub models: Box<dyn Fn(Endpoint) -> Receiver<Result<Vec<String>, Failure>>>,
}

/// One line of the conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Line {
    You {
        text: String,
        spoken: bool,
    },
    /// A command it ran, in the owner's language; whether it did what it was asked, once known.
    Step {
        label: String,
        done: Option<bool>,
    },
    /// What it would do to many messages; the owner's answer, once given.
    Plan {
        steps: Vec<PlanLine>,
        answer: Option<bool>,
    },
    Reply(String),
    Problem(String),
}

/// The key of the server in use.
#[derive(Default)]
enum KeyState {
    #[default]
    Unread,
    Reading(Receiver<Option<Secret>>),
    Read(Secret),
}

enum Mic {
    On(Box<dyn Recording>),
    /// It has ended, and is being made into a file.
    Ending(Receiver<Option<Vec<u8>>>),
}

struct Running {
    requests: Receiver<ControlRequest>,
    events: Receiver<Event>,
    answers: Sender<bool>,
    stop: Arc<AtomicBool>,
    /// The messages being written when it began: a new one is brought to the owner at the end.
    writing: Vec<u64>,
}

/// What the panel keeps while the window is open.
#[derive(Default)]
pub(crate) struct State {
    pub open: bool,
    setup: bool,
    input: String,
    lines: Vec<Line>,
    history: Arc<Mutex<Vec<Value>>>,
    running: Option<Running>,
    mic: Option<Mic>,
    key: KeyState,
    /// The server `key` belongs to.
    key_of: String,
    /// The setup page's fields.
    draft: Option<Config>,
    draft_key: Secret,
    show_key: bool,
    models: Option<Receiver<Result<Vec<String>, Failure>>>,
    checked: Option<Result<Vec<String>, String>>,
    focus: bool,
    follow: bool,
}

/// The most of a request, in characters.
const MOST_SAID: usize = 4_000;
/// The most lines kept on screen.
const MOST_LINES: usize = 400;

impl State {
    pub fn busy(&self) -> bool {
        self.running.is_some()
    }

    fn push(&mut self, line: Line) {
        self.lines.push(line);
        if self.lines.len() > MOST_LINES {
            self.lines.drain(..self.lines.len() - MOST_LINES);
        }
        self.follow = true;
    }
}

/// Why a request came to nothing, in the owner's language.
fn failure(f: &Failure) -> String {
    match f {
        Failure::KeyRefused => tl!("The provider refused the key. Check it in the assistant's settings.").into(),
        Failure::TooMany => tl!("The provider's limit for your plan is reached. Wait a minute, then ask again.").into(),
        Failure::Unreachable(why) => i18n::fmt(tl!("The provider can't be reached: {why}"), &[("why", why)]),
        Failure::Refused(status, why) if why.is_empty() => i18n::fmt(tl!("The provider answered with error {n}."), &[("n", &status.to_string())]),
        Failure::Refused(_, why) => i18n::fmt(tl!("The provider refused the request: {why}"), &[("why", why)]),
        Failure::Unreadable => tl!("The provider's answer couldn't be read. Another model may work better.").into(),
        Failure::NothingHeard => tl!("Nothing was heard. Check the microphone, then try again.").into(),
        Failure::TooManySteps => tl!("This took too many steps and was ended. Ask for a smaller part of it.").into(),
        Failure::Stopped => tl!("Stopped. What was already done stays done.").into(),
    }
}

/// What a step is called on screen: the command's own name, or what the tool does.
fn step_label(app: &MailApp, id: &str) -> String {
    match id {
        "list_folders" => tl!("Looking at the folders").into(),
        "list_messages" => tl!("Searching the messages").into(),
        "read_message" => tl!("Reading a message").into(),
        "send_message" => tl!("Sending a message").into(),
        "list_events" => tl!("Looking at the calendar").into(),
        "list_contacts" => tl!("Looking for a contact").into(),
        "list_tasks" => tl!("Looking at the tasks").into(),
        "list_commands" => tl!("Looking for a command").into(),
        "survey_folder" => tl!("Looking at who fills the folder").into(),
        "organize" => tl!("Preparing a plan").into(),
        "batch" => tl!("Running several commands").into(),
        "compose.set" | "compose.type" => tl!("Writing the message").into(),
        "mail.list" => tl!("Searching the messages").into(),
        "mail.get" => tl!("Reading a message").into(),
        id => match app.session.registry.get(id) {
            Some(spec) => tl!(spec.label).to_string(),
            None => crate::UI_COMMANDS.iter().find(|c| c.0 == id).map_or_else(|| id.to_string(), |c| tl!(c.1).to_string()),
        },
    }
}

/// What the window shows, for the model: the time, and what "this message" means. Ids and the
/// owner's own addresses only, never text of a message.
fn context(app: &MailApp) -> String {
    let s = &app.session;
    let now = s.local_now();
    let folder = s.mailbox.folder(s.view.folder);
    let me: Vec<Value> = s.mailbox.accounts.iter().take(20).map(|a| json!({"account": a.id, "email": a.email, "name": a.name})).collect();
    json!({
        "now": now.iso(),
        "weekday": format!("{:?}", now.date.weekday()),
        "module": format!("{:?}", s.view.module).to_lowercase(),
        "folder": folder.map(|f| f.id),
        "selected": s.sel.messages.iter().rev().take(200).collect::<Vec<_>>(),
        "selectedEvent": s.sel.event,
        "selectedTask": s.sel.task,
        "selectedContact": s.sel.contact,
        "compose": s.compose_id(),
        "owner": me,
    })
    .to_string()
}

/// `ui.assistant`: open or close the panel, ask something, or stop.
pub(crate) fn command(app: &mut MailApp, p: &Value) -> Result<Value, String> {
    if app.services.assistant.is_none() {
        return Err(tl!("The assistant needs the desktop app.").into());
    }
    if p.get("stop").and_then(Value::as_bool) == Some(true) {
        stop(app);
    }
    if let Some(prompt) = p.get("prompt") {
        let prompt = prompt.as_str().map(str::trim).filter(|t| !t.is_empty()).ok_or("`prompt` is text")?.to_string();
        app.assistant.open = true;
        poll_key(app);
        ask(app, Said::Text(prompt))?;
    } else if p.get("stop").is_none() {
        let open = p.get("value").and_then(Value::as_bool).unwrap_or(!app.assistant.open);
        app.assistant.open = open;
        app.assistant.focus = open;
        if !open {
            app.assistant.mic = None;
            app.assistant.setup = false;
        }
    }
    Ok(inspect(app))
}

/// The panel as `ui.inspect` and `ui.assistant` tell it.
pub(crate) fn inspect(app: &MailApp) -> Value {
    let a = &app.assistant;
    let lines: Vec<Value> = a
        .lines
        .iter()
        .map(|l| match l {
            Line::You { text, spoken } => json!({"you": text, "spoken": spoken}),
            Line::Step { label, done } => json!({"step": label, "done": done}),
            Line::Plan { steps, answer } => json!({"plan": steps.iter().map(plan_text).collect::<Vec<_>>(), "answer": answer}),
            Line::Reply(text) => json!({"reply": text}),
            Line::Problem(text) => json!({"problem": text}),
        })
        .collect();
    json!({"open": a.open, "enabled": app.ui.assistant.enabled, "busy": a.busy(), "lines": lines})
}

/// A step of a plan in one line.
fn plan_text(s: &PlanLine) -> String {
    let count = tln!(s.count, "{n} message", "{n} messages");
    match s.action {
        Action::Archive => i18n::fmt(tl!("Archive: {count}"), &[("count", &count)]),
        Action::Move if s.new_folder => i18n::fmt(tl!("New folder {folder}: {count}"), &[("folder", &s.to), ("count", &count)]),
        Action::Move => i18n::fmt(tl!("Move to {folder}: {count}"), &[("folder", &s.to), ("count", &count)]),
        Action::Delete => i18n::fmt(tl!("To Deleted Items: {count}"), &[("count", &count)]),
        Action::MarkRead => i18n::fmt(tl!("Mark as read: {count}"), &[("count", &count)]),
        Action::Categorize => i18n::fmt(tl!("Category {category}: {count}"), &[("category", &s.to), ("count", &count)]),
    }
}

/// Who a step's messages are from, and what stays.
fn plan_detail(s: &PlanLine) -> String {
    let mut parts = Vec::new();
    if !s.from.is_empty() {
        let mut from = s.from.join(", ");
        if s.more > 0 {
            from.push_str(&tln!(s.more, " and {n} other", " and {n} others"));
        }
        parts.push(from);
    }
    if s.kept > 0 {
        parts.push(tln!(s.kept, "{n} flagged or pinned message stays", "{n} flagged or pinned messages stay"));
    }
    parts.join(" · ")
}

/// The owner's answer to the plan that waits.
fn answer(app: &mut MailApp, yes: bool) {
    let Some(running) = &app.assistant.running else { return };
    if let Some(Line::Plan { answer, .. }) = app.assistant.lines.iter_mut().rev().find(|l| matches!(l, Line::Plan { answer: None, .. })) {
        *answer = Some(yes);
        let _ = running.answers.send(yes);
    }
}

fn stop(app: &mut MailApp) {
    if let Some(running) = &app.assistant.running {
        running.stop.store(true, Ordering::Relaxed);
    }
}

fn ask(app: &mut MailApp, said: Said) -> Result<(), String> {
    let config = app.ui.assistant.clone();
    if !config.enabled || !config.is_safe() {
        return Err(tl!("Set the assistant up first.").into());
    }
    if app.assistant.busy() {
        return Err(tl!("The assistant is still working on the last request.").into());
    }
    let key = match &app.assistant.key {
        KeyState::Read(key) => key.clone(),
        _ => return Err(tl!("The key is still being read: try again in a moment.").into()),
    };
    if key.as_str().is_empty() && !config.is_local() {
        app.assistant.setup = true;
        return Err(tl!("Set the assistant up first.").into());
    }
    let context = context(app);
    let writing = app.session.all_composing().map(|c| c.id).collect();
    let Some(host) = &app.services.assistant else { return Err(tl!("The assistant needs the desktop app.").into()) };
    let said = match said {
        Said::Text(t) => {
            let t: String = t.chars().take(MOST_SAID).collect();
            app.assistant.push(Line::You { text: t.clone(), spoken: false });
            Said::Text(t)
        }
        voice => voice,
    };
    let (requests_tx, requests) = channel();
    let (events_tx, events) = channel();
    let (answers_tx, answers) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    app.assistant.running = Some(Running { requests, events, answers: answers_tx, stop: stop.clone(), writing });
    (host.run)(Job {
        to: config.with_key(&key),
        said,
        context,
        history: app.assistant.history.clone(),
        requests: requests_tx,
        events: events_tx,
        answers,
        stop,
    });
    Ok(())
}

/// Read the key of the server in use, once, on a thread: the store may ask the owner to unlock it.
fn poll_key(app: &mut MailApp) {
    let name = app.ui.assistant.key_name().unwrap_or_default();
    if name != app.assistant.key_of {
        app.assistant.key_of = name.clone();
        app.assistant.key = KeyState::Unread;
    }
    match &app.assistant.key {
        KeyState::Unread => {
            let store = app.services.secrets.clone().filter(|_| app.ui.assistant.enabled && app.ui.remember_sign_in && !app.ui.assistant.is_local());
            app.assistant.key = match store {
                Some(store) => {
                    let (tx, rx) = channel();
                    let wake = app.ctx.clone();
                    let spawned = std::thread::Builder::new().name("assistant key".into()).spawn(move || {
                        let _ = tx.send(store.get(&name).map(Secret::from));
                        if let Some(ctx) = wake {
                            ctx.request_repaint();
                        }
                    });
                    if spawned.is_ok() { KeyState::Reading(rx) } else { KeyState::Read(Secret::default()) }
                }
                None => KeyState::Read(Secret::default()),
            };
        }
        KeyState::Reading(rx) => match rx.try_recv() {
            Ok(key) => app.assistant.key = KeyState::Read(key.unwrap_or_default()),
            Err(TryRecvError::Disconnected) => app.assistant.key = KeyState::Read(Secret::default()),
            Err(TryRecvError::Empty) => {}
        },
        KeyState::Read(_) => {}
    }
}

/// Once a frame, drawn or not: what the assistant wants run, and what it says.
pub(crate) fn poll(app: &mut MailApp, ctx: &egui::Context) {
    if app.assistant.open {
        poll_key(app);
    }
    if let Some(running) = app.assistant.running.take() {
        // What it asks for runs as an agent's request from the control channel does.
        app.answer_requests(ctx, &running.requests);
        let mut over = false;
        loop {
            match running.events.try_recv() {
                Ok(Event::Heard(text)) => app.assistant.push(Line::You { text, spoken: true }),
                Ok(Event::Step(id)) => {
                    let label = step_label(app, &id);
                    app.assistant.push(Line::Step { label, done: None });
                }
                Ok(Event::Stepped(ok)) => {
                    if let Some(Line::Step { done, .. }) = app.assistant.lines.iter_mut().rev().find(|l| matches!(l, Line::Step { done: None, .. })) {
                        *done = Some(ok);
                    }
                }
                Ok(Event::Plan(steps)) => {
                    app.assistant.open = true;
                    app.assistant.push(Line::Plan { steps, answer: None });
                }
                Ok(Event::Reply(text)) => {
                    app.assistant.push(Line::Reply(text));
                    over = true;
                }
                Ok(Event::Failed(why)) => {
                    app.assistant.push(Line::Problem(failure(&why)));
                    over = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if !over {
                        app.assistant.push(Line::Problem(tl!("The assistant stopped unexpectedly.").into()));
                    }
                    over = true;
                    break;
                }
            }
        }
        if over {
            // (A plan nobody answered is answered by the end.)
            for line in &mut app.assistant.lines {
                if let Line::Plan { answer: answer @ None, .. } = line {
                    *answer = Some(false);
                }
            }
            // A message it wrote is the owner's to read now: its window comes in front.
            let new = app.session.all_composing().map(|c| c.id).find(|c| !running.writing.contains(c));
            if let Some(compose) = new {
                let _ = crate::windows::compose_window::pop_out(app, compose);
            }
        } else {
            app.assistant.running = Some(running);
        }
    }
    match app.assistant.mic.take() {
        Some(Mic::Ending(rx)) => match rx.try_recv() {
            Ok(Some(wav)) => {
                if let Err(why) = ask(app, Said::Voice(wav)) {
                    app.assistant.push(Line::Problem(why));
                }
            }
            Ok(None) | Err(TryRecvError::Disconnected) => app.assistant.push(Line::Problem(failure(&Failure::NothingHeard))),
            Err(TryRecvError::Empty) => app.assistant.mic = Some(Mic::Ending(rx)),
        },
        Some(Mic::On(r)) => match r.trouble() {
            Some(why) => app.assistant.push(Line::Problem(i18n::fmt(tl!("The microphone can't be used: {why}"), &[("why", &why)]))),
            None => app.assistant.mic = Some(Mic::On(r)),
        },
        None => {}
    }
    if let Some(rx) = app.assistant.models.take() {
        match rx.try_recv() {
            Ok(r) => app.assistant.checked = Some(r.map_err(|f| failure(&f))),
            Err(TryRecvError::Empty) => app.assistant.models = Some(rx),
            Err(TryRecvError::Disconnected) => {}
        }
    }
}

/// Ctrl+J opens the panel and closes it.
pub(crate) fn keys(app: &mut MailApp, ctx: &egui::Context) {
    if app.services.assistant.is_some()
        && app.dialog.is_none()
        && app.asking.is_empty()
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::J))
    {
        let _ = command(app, &json!({}));
    }
}

/// The panel, at the right of the window, when it is open.
pub(crate) fn show(app: &mut MailApp, ui: &mut Ui) {
    if !app.assistant.open || app.services.assistant.is_none() {
        return;
    }
    let t = Tokens::get(ui.ctx());
    let max = (ui.available_width() * 0.5).clamp(280.0, 560.0);
    let frame = egui::Frame::NONE.fill(t.surface).stroke(Stroke::new(1.0, t.border)).inner_margin(Margin::same(12));
    let panel = egui::Panel::right("assistant").default_size(340.0f32.min(max)).size_range(280.0..=max).resizable(true).frame(frame);
    let shown = panel.show(ui, |ui| {
        heading(app, ui);
        ui.add_space(6.0);
        if app.assistant.setup || !app.ui.assistant.enabled {
            egui::ScrollArea::vertical().id_salt("assistant_setup").show(ui, |ui| setup(app, ui));
        } else {
            egui::Panel::bottom("assistant_input").frame(egui::Frame::NONE).show_separator_line(false).show(ui, |ui| input(app, ui));
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| conversation(app, ui));
        }
    });
    app.hit.add("assistant", 0, shown.response.rect);
}

fn heading(app: &mut MailApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
        crate::icons::paint(ui.painter(), r, "assistant", t.icon, t.accent);
        ui.label(RichText::new(tl!("Assistant")).font(semibold(15.0)).color(t.text));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if icon_button(ui, "close", tl!("Close"), 12.0, true).clicked() {
                let _ = command(app, &json!({"value": false}));
            }
            if app.ui.assistant.enabled {
                let r = icon_button(ui, "options", tl!("Assistant Settings"), 16.0, true);
                app.hit.add("assistantSetup", 0, r.rect);
                if r.clicked() {
                    app.assistant.setup = !app.assistant.setup;
                    app.assistant.draft = None;
                }
                let some = !app.assistant.lines.is_empty() && !app.assistant.busy();
                if icon_button(ui, "new", tl!("New Conversation"), 16.0, some).clicked() && some {
                    app.assistant.lines.clear();
                    app.assistant.history = Default::default();
                    app.assistant.focus = true;
                }
            }
        });
    });
}

/// Requests to start from, which show what can be asked.
fn examples() -> [&'static str; 6] {
    [
        tl!("Summarise my unread mail"),
        tl!("Tidy my inbox into a few folders"),
        tl!("Archive the mail older than six months"),
        tl!("Draft a reply to this message"),
        tl!("What is on my calendar this week?"),
        tl!("Remind me on Friday to call the bank"),
    ]
}

fn conversation(app: &mut MailApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    if app.assistant.lines.is_empty() {
        ui.add_space(8.0);
        ui.label(RichText::new(tl!("Say what you want done, by voice or in writing.")).font(medium(13.0)).color(t.text));
        ui.add_space(8.0);
        for text in examples() {
            let button = egui::Button::new(RichText::new(text).font(regular(12.5)).color(t.text)).wrap().fill(t.surface_sunken).corner_radius(6.0);
            if ui.add_sized(vec2(ui.available_width(), 32.0), button).clicked() {
                app.assistant.input = text.to_string();
                app.assistant.focus = true;
            }
            ui.add_space(2.0);
        }
        return;
    }
    let follow = std::mem::take(&mut app.assistant.follow);
    let working = app.assistant.busy();
    let mut said = None;
    let mut marks = Vec::new();
    egui::ScrollArea::vertical().id_salt("assistant_lines").auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        for line in &app.assistant.lines {
            match line {
                Line::You { text, spoken } => {
                    ui.add_space(4.0);
                    egui::Frame::NONE.fill(t.accent_soft).corner_radius(8.0).inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        if *spoken {
                            ui.label(RichText::new(tl!("You said")).font(regular(11.0)).color(t.accent_soft_text));
                        }
                        ui.add(egui::Label::new(RichText::new(text).font(regular(13.0)).color(t.accent_soft_text)).wrap().selectable(true));
                    });
                }
                Line::Step { label, done } => {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                        match done {
                            None => egui::Spinner::new().size(12.0).color(t.accent).paint_at(ui, r),
                            Some(true) => crate::icons::paint(ui.painter(), r, "check", t.green, t.green),
                            Some(false) => crate::icons::paint(ui.painter(), r, "close", t.red, t.red),
                        }
                        ui.add(egui::Label::new(RichText::new(label).font(regular(12.0)).color(t.text_dim)).truncate());
                    });
                }
                Line::Plan { steps, answer } => {
                    let frame = egui::Frame::NONE.stroke(Stroke::new(1.0, t.border_strong)).corner_radius(8.0).inner_margin(Margin::same(10));
                    frame.show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.label(RichText::new(tl!("Proposed plan")).font(semibold(13.0)).color(t.text));
                        for s in steps {
                            ui.add(egui::Label::new(RichText::new(plan_text(s)).font(medium(12.5)).color(t.text)).wrap());
                            let detail = plan_detail(s);
                            if !detail.is_empty() {
                                ui.add(egui::Label::new(RichText::new(detail).font(regular(11.5)).color(t.text_dim)).wrap());
                            }
                        }
                        ui.add_space(4.0);
                        match answer {
                            None => {
                                ui.horizontal(|ui| {
                                    let yes = primary_button(ui, tl!("Apply"), true);
                                    let no = plain_button(ui, tl!("Cancel"));
                                    marks.push(("assistantApply", yes.rect));
                                    marks.push(("assistantCancel", no.rect));
                                    if yes.clicked() || no.clicked() {
                                        said = Some(yes.clicked());
                                    }
                                });
                            }
                            Some(true) => {
                                ui.label(RichText::new(tl!("Applied. Ctrl+Z undoes it step by step.")).font(regular(12.0)).color(t.green));
                            }
                            Some(false) => {
                                ui.label(RichText::new(tl!("Not applied: nothing was changed.")).font(regular(12.0)).color(t.text_dim));
                            }
                        }
                    });
                }
                Line::Reply(text) => {
                    ui.add(egui::Label::new(RichText::new(text).font(regular(13.0)).color(t.text)).wrap().selectable(true));
                }
                Line::Problem(text) => {
                    ui.add(egui::Label::new(RichText::new(text).font(regular(13.0)).color(t.red)).wrap().selectable(true));
                }
            }
        }
        if working {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(12.0).color(t.accent));
                ui.label(RichText::new(tl!("Working…")).font(regular(12.0)).color(t.text_dim));
            });
        }
        if follow {
            ui.scroll_to_cursor(Some(Align::BOTTOM));
        }
    });
    for (name, rect) in marks {
        app.hit.add(name, 0, rect);
    }
    if let Some(yes) = said {
        answer(app, yes);
    }
}

fn input(app: &mut MailApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    ui.add_space(8.0);
    if let Some(Mic::On(r)) = &app.assistant.mic {
        let level = r.level().clamp(0.0, 1.0);
        ui.label(RichText::new(tl!("Listening… Click Done when you have finished.")).font(medium(12.5)).color(t.text));
        let (bar, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
        ui.painter().rect_filled(bar, 3.0, t.track);
        // (Speech is quiet beside the loudest a microphone takes: its root fills the bar better.)
        let filled = egui::Rect::from_min_size(bar.min, vec2(bar.width() * level.sqrt(), bar.height()));
        ui.painter().rect_filled(filled, 3.0, t.accent);
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if primary_button(ui, tl!("Done"), true).clicked() {
                finish_recording(app);
            }
            if plain_button(ui, tl!("Cancel")).clicked() {
                app.assistant.mic = None;
            }
        });
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        return;
    }
    let ready = !app.assistant.busy() && app.assistant.mic.is_none();
    let id = egui::Id::unique("assistant_text");
    // Enter sends; Shift+Enter starts a line.
    let enter = ui.memory(|m| m.has_focus(id)) && crate::keys::take_enter_out(ui.ctx(), ui.layer_id());
    let edit = TextEdit::multiline(&mut app.assistant.input)
        .id(id)
        .hint_text(tl!("Ask, or click the microphone and speak"))
        .desired_rows(2)
        .desired_width(f32::INFINITY)
        .char_limit(MOST_SAID);
    let field = ui.add(edit);
    app.hit.add("assistantText", 0, field.rect);
    if std::mem::take(&mut app.assistant.focus) {
        field.request_focus();
    }
    ui.add_space(4.0);
    let mut send = enter && ready;
    ui.horizontal(|ui| {
        let can_record = app.services.assistant.as_ref().is_some_and(|h| h.record.is_some());
        let r = crate::widgets::icon_text_button(ui, "microphone", tl!("Speak"), ready && can_record);
        app.hit.add("assistantSpeak", 0, r.rect);
        if r.on_hover_text(tl!("Dictate a command. The recording goes to the provider you chose, and isn't kept.")).clicked()
            && ready
            && can_record
            && let Some(record) = app.services.assistant.as_ref().and_then(|h| h.record.as_ref())
        {
            app.assistant.mic = Some(Mic::On(record()));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if app.assistant.busy() {
                if plain_button(ui, tl!("Stop")).clicked() {
                    stop(app);
                }
            } else {
                let some = !app.assistant.input.trim().is_empty();
                let r = primary_button(ui, tl!("Ask"), some && ready);
                app.hit.add("assistantAsk", 0, r.rect);
                send |= r.clicked();
            }
        });
    });
    let said = app.assistant.input.trim().to_string();
    if send && ready && !said.is_empty() {
        match ask(app, Said::Text(said)) {
            Ok(()) => app.assistant.input.clear(),
            Err(why) => app.assistant.push(Line::Problem(why)),
        }
        app.assistant.focus = true;
    }
}

fn finish_recording(app: &mut MailApp) {
    if let Some(Mic::On(r)) = app.assistant.mic.take() {
        app.assistant.mic = Some(Mic::Ending(r.finish()));
    }
}

/// The page that turns the assistant on, and its settings afterwards.
fn setup(app: &mut MailApp, ui: &mut Ui) {
    let t = Tokens::get(ui.ctx());
    let mut c = app.assistant.draft.clone().unwrap_or_else(|| app.ui.assistant.clone());
    let before = c.clone();
    ui.spacing_mut().item_spacing.y = 6.0;
    let small = |text: &str| RichText::new(text).font(regular(12.0)).color(t.text_dim);
    let name = |text: &str| RichText::new(text).font(medium(12.5)).color(t.text);

    ui.label(name(tl!("Provider")));
    let chosen = c.preset().map_or(tl!("Another server"), |p| p.name);
    egui::ComboBox::from_id_salt("assistant_provider").width(ui.available_width()).selected_text(chosen).show_ui(ui, |ui| {
        for p in PRESETS {
            if ui.selectable_label(c.preset().is_some_and(|now| now.id == p.id), p.name).clicked() {
                c.take(p);
            }
        }
        if ui.selectable_label(c.preset().is_none(), tl!("Another server")).clicked() && c.preset().is_some() {
            c.base = "https://".into();
            c.model.clear();
            c.voice_model.clear();
        }
    });
    if c.preset().is_none() {
        ui.label(name(tl!("Address")));
        ui.add(TextEdit::singleline(&mut c.base).desired_width(f32::INFINITY).char_limit(300));
        ui.label(small(tl!("The address of a server with an OpenAI-compatible interface, up to /v1.")));
    }
    if !c.is_local() {
        ui.label(name(tl!("Key")));
        let watch = app.secret_watch();
        let hint = if app.ui.assistant.enabled && c.key_name() == app.ui.assistant.key_name() { tl!("Unchanged") } else { "" };
        let (key, shown) = (&mut app.assistant.draft_key, &mut app.assistant.show_key);
        crate::secret_field::field(ui, key.text_mut(), shown, watch, Margin::symmetric(4, 2), |e| e.hint_text(hint).char_limit(500));
        if let Some(page) = c.preset().map(|p| p.keys_page).filter(|p| !p.is_empty())
            && ui.link(RichText::new(tl!("Get a key from the provider")).font(regular(12.0))).clicked()
            && let Some(open) = &app.services.open_page
        {
            open(page);
        }
    }
    ui.label(name(tl!("Model")));
    model_field(app, ui, &mut c.model, "assistant_model");
    ui.label(name(tl!("Model for voice")));
    model_field(app, ui, &mut c.voice_model, "assistant_voice_model");
    ui.label(small(tl!("Left empty, the model above listens to the recording itself, if it can.")));
    ui.label(name(tl!("Language you speak")));
    let languages = [("", tl!("Detected")), ("fr", "Français"), ("mg", "Malagasy"), ("en", "English"), ("es", "Español"), ("de", "Deutsch")];
    let now = languages.iter().find(|l| l.0 == c.language).map_or(c.language.as_str(), |l| l.1).to_string();
    egui::ComboBox::from_id_salt("assistant_language").width(ui.available_width()).selected_text(now).show_ui(ui, |ui| {
        for (code, label) in languages {
            if ui.selectable_label(c.language == code, label).clicked() {
                c.language = code.into();
            }
        }
    });

    ui.add_space(4.0);
    let (fill, _) = t.notice(t.accent);
    egui::Frame::NONE.fill(fill).corner_radius(6.0).inner_margin(Margin::same(10)).show(ui, |ui| {
        let text = if c.is_local() {
            tl!("Your requests, and the messages, events and contacts the assistant reads for them, go to the server on this computer and nowhere else.")
        } else {
            tl!(
                "Your requests and recordings, and the messages, events and contacts the assistant reads for them, are sent to this provider, under its terms. Nothing is sent until you ask for something."
            )
        };
        ui.add(egui::Label::new(RichText::new(text).font(regular(12.0)).color(t.text)).wrap());
    });
    ui.label(small(tl!("Sending, deleting for good and changing settings always wait for your click.")));

    if let Some(Err(why)) = &app.assistant.checked {
        ui.add(egui::Label::new(RichText::new(why).font(regular(12.0)).color(t.red)).wrap());
    } else if let Some(Ok(models)) = &app.assistant.checked {
        ui.label(RichText::new(tln!(models.len(), "Connected: {n} model", "Connected: {n} models")).font(regular(12.0)).color(t.green));
    }
    if c.origin() != before.origin() {
        app.assistant.checked = None;
        app.assistant.draft_key.clear();
    }

    let typed = Secret::new(app.assistant.draft_key.trim());
    let held = match &app.assistant.key {
        KeyState::Read(key) if c.key_name() == app.ui.assistant.key_name() => key.clone(),
        _ => Secret::default(),
    };
    let key = if typed.as_str().is_empty() { held } else { typed.clone() };
    let good = c.is_safe() && !c.model.trim().is_empty() && (c.is_local() || !key.as_str().is_empty());
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let r = primary_button(ui, if app.ui.assistant.enabled { tl!("Save") } else { tl!("Turn On") }, good);
        app.hit.add("assistantSave", 0, r.rect);
        if r.clicked() && good {
            save(app, &c, &typed);
            return;
        }
        let checking = app.assistant.models.is_some();
        if checking {
            ui.add(egui::Spinner::new().size(14.0).color(t.accent));
        } else if plain_button(ui, tl!("Test")).clicked()
            && c.is_safe()
            && let Some(host) = &app.services.assistant
        {
            app.assistant.models = Some((host.models)(c.with_key(&key)));
        }
    });
    if app.ui.assistant.enabled && ui.link(RichText::new(tl!("Turn the assistant off and forget the key")).font(regular(12.0))).clicked() {
        turn_off(app);
        return;
    }
    if app.assistant.setup || !app.ui.assistant.enabled {
        app.assistant.draft = Some(c);
    }
}

/// A model's name, typed, or chosen among those the provider listed.
fn model_field(app: &MailApp, ui: &mut Ui, value: &mut String, id: &str) {
    ui.add(TextEdit::singleline(value).desired_width(f32::INFINITY).char_limit(200));
    if let Some(Ok(models)) = &app.assistant.checked
        && !models.is_empty()
    {
        egui::ComboBox::from_id_salt(id).width(ui.available_width()).selected_text(tl!("Choose from the list")).show_ui(ui, |ui| {
            for m in models {
                if ui.selectable_label(value == m, m).clicked() {
                    value.clone_from(m);
                }
            }
        });
    }
}

fn save(app: &mut MailApp, c: &Config, typed: &Secret) {
    let mut c = c.clone();
    c.enabled = true;
    c.base = c.address().to_string();
    let name = c.key_name().unwrap_or_default();
    if !typed.as_str().is_empty() {
        app.assistant.key = KeyState::Read(typed.clone());
        app.assistant.key_of.clone_from(&name);
        if let Some(store) = app.services.secrets.clone().filter(|_| app.ui.remember_sign_in) {
            app.index_secret_key(name.clone());
            let key = typed.clone();
            // (A key that couldn't be kept is asked for again at the next start.)
            let _ = std::thread::Builder::new().name("assistant key".into()).spawn(move || {
                if let Err(e) = store.set(&name, &key) {
                    log::warn!("the assistant's key couldn't be kept: {e}");
                }
            });
        }
    }
    app.ui.assistant = c;
    let a = &mut app.assistant;
    a.draft = None;
    a.draft_key.clear();
    a.show_key = false;
    a.setup = false;
    a.focus = true;
}

fn turn_off(app: &mut MailApp) {
    stop(app);
    if let (Some(name), Some(store)) = (app.ui.assistant.key_name(), app.services.secrets.clone()) {
        // (Its name stays noted, so that Remove All Data asks for it again if the store was locked.)
        let _ = std::thread::Builder::new().name("assistant key".into()).spawn(move || store.delete(&name));
    }
    app.ui.assistant = Config::default();
    app.assistant = State { open: true, ..State::default() };
}

#[cfg(test)]
#[path = "assistant_tests.rs"]
mod assistant_tests;
