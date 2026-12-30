// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The requests of the control channel in line for the window. However many clients ask, and
//! however much, the window goes on drawing and taking what the owner does:
//!
//! - What reads the whole mailbox or a very long message (a list, a search, a folder written out:
//!   [`Session::reads_in_background`]) runs on a thread of its own, one at a time, over a copy
//!   of the session made when its turn comes ([`mailcraft_engine::Reader`]). What an agent may do
//!   is judged before it runs, and again when it is answered, on the window as it is then.
//! - Everything else runs on the window's thread as before, for [`SLICE_MS`] a frame, always at
//!   least one; and not in a moment when the owner is clicking or typing ([`OWNER_QUIET_MS`]),
//!   for [`HELD_MOST_MS`] at most.
//! - Clients take turns, one request each. A client's own run in the order it sent them, each
//!   once the one before is done, so that it finds what that one changed.
//! - At most [`MOST_WAITING`] wait; more are refused at once. Those of a client that has gone are
//!   dropped, and what is being read for it stops.
//! - When another mailbox is opened, what was asked of the one before is answered with an error: the
//!   folders and messages it names are that one's ([`Queue::follow_mailbox`]).

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

use mailcraft_engine::{Bodies, Finished, Found, IN_BACKGROUND, Reader, Session};
use mailcraft_model::Id;
use serde_json::{Value, json};

use crate::control::{self, ControlRequest, Outcome};
use crate::{MailApp, now_ms};

/// Requests waiting at once, an agent's and the owner's scripts' counted apart, so that agents
/// never crowd the owner's out.
pub(crate) const MOST_WAITING: usize = 64;

/// What a request over [`MOST_WAITING`] is answered.
pub(crate) const FULL: &str = "too many requests are waiting: ask again in a moment";

/// What a request is answered whose mailbox was replaced before it was done.
pub(crate) const ANOTHER_MAILBOX: &str = "another mailbox was opened before this was done: nothing was done. Ask again";

/// How long requests are run for in one frame, in milliseconds (the last one begun is finished).
const SLICE_MS: f64 = 6.0;

/// After the owner clicked or typed, requests wait this long, in milliseconds: what they do next
/// comes first.
const OWNER_QUIET_MS: f64 = 250.0;

/// But for no longer than this in all, in milliseconds: an owner who writes without a pause
/// doesn't hold agents up for good.
const HELD_MOST_MS: f64 = 1_000.0;

/// How often what is being read is read again when the mailbox changed under it (an account or a
/// message it lists has gone), before the client is told to ask again.
const MOST_AGAIN: u32 = 2;

/// How long the reading thread keeps the bodies the last search brought in, for the next one.
#[cfg(not(target_arch = "wasm32"))]
const KEPT: Duration = Duration::from_secs(30);

/// Whether anybody waits for a request's answer: shared by the request and its connection.
#[derive(Clone, Default)]
pub struct Asker(Arc<Asked>);

#[derive(Default)]
struct Asked {
    /// The client was told the time was up: what only reads for it isn't wanted any more.
    unwanted: AtomicBool,
    /// Its connection is gone: nothing it asked and that hasn't begun is done.
    gone: AtomicBool,
}

impl Asker {
    /// The client has been told that its time is up.
    pub fn timed_out(&self) {
        self.0.unwanted.store(true, Ordering::Relaxed);
    }

    /// The client's connection has gone.
    pub fn left(&self) {
        self.0.gone.store(true, Ordering::Relaxed);
        self.timed_out();
    }

    fn unwanted(&self) -> bool {
        self.0.unwanted.load(Ordering::Relaxed)
    }

    pub fn gone(&self) -> bool {
        self.0.gone.load(Ordering::Relaxed)
    }
}

/// A number for a client of the control channel: one connection is one client.
pub fn new_client() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// A client's requests, in the order it sent them.
struct Client {
    id: u64,
    requests: VecDeque<ControlRequest>,
}

/// The requests waiting, and the one being read for.
pub(crate) struct Queue {
    /// The clients with a request waiting, the next in turn first.
    clients: VecDeque<Client>,
    reads: Reads,
    /// The mailbox all of them were asked of ([`Session::openings`]).
    opening: u64,
    /// The frame in which the owner last did something, and when.
    owner: Option<(u64, f64)>,
    /// Since when requests wait for the owner.
    held_since: Option<f64>,
    pub(crate) slice_ms: f64,
    pub(crate) quiet_ms: f64,
    pub(crate) held_most_ms: f64,
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            clients: VecDeque::new(),
            reads: Reads::default(),
            opening: 0,
            owner: None,
            held_since: None,
            slice_ms: SLICE_MS,
            // (A test that says nothing of it doesn't wait for a clock.)
            quiet_ms: if cfg!(test) { 0.0 } else { OWNER_QUIET_MS },
            held_most_ms: HELD_MOST_MS,
        }
    }
}

impl Queue {
    /// Take in what the connections sent, up to a number of requests: what is refused may be
    /// asked again at once, and there is no end to that.
    fn receive(&mut self, rx: &Receiver<ControlRequest>) {
        for _ in 0..MOST_WAITING.saturating_mul(4) {
            let Ok(req) = rx.try_recv() else { return };
            let agents = req.agent.is_some();
            let waiting = self.clients.iter().flat_map(|c| &c.requests).filter(|r| r.agent.is_some() == agents).count();
            if waiting >= MOST_WAITING {
                let _ = req.reply.send(json!({"ok": false, "error": FULL}));
                continue;
            }
            match self.clients.iter_mut().find(|c| c.id == req.client) {
                Some(client) => client.requests.push_back(req),
                None => self.clients.push_back(Client { id: req.client, requests: VecDeque::from([req]) }),
            }
        }
    }

    /// When another mailbox has taken the place of the one the requests were asked of, answer them
    /// so, the one being read for too: an id they name may be another message's in this one. What
    /// is about the program rather than its mailbox (`app.status`, `app.quit`) stays in line.
    fn follow_mailbox(&mut self, s: &Session) {
        if self.opening == s.openings() {
            return;
        }
        self.opening = s.openings();
        let answer = |r: &ControlRequest| drop(r.reply.send(json!({"ok": false, "error": ANOTHER_MAILBOX})));
        if let Some(running) = self.halt() {
            answer(&running.request);
        }
        for client in &mut self.clients {
            client.requests.retain(|r| {
                let stays = r.method.starts_with("app.");
                if !stays {
                    answer(r);
                }
                stays
            });
        }
        self.clients.retain(|c| !c.requests.is_empty());
    }

    /// Drop what nobody waits for: everything of a client that has gone, and what only reads for
    /// one whose time is up.
    fn drop_unwanted(&mut self, s: &Session) {
        for client in &mut self.clients {
            client.requests.retain(|r| !r.asker.gone() && !(r.asker.unwanted() && background(s, r).is_some()));
        }
        self.clients.retain(|c| !c.requests.is_empty());
    }

    /// Whether the client `c` has a request that can go now: not while one of its own is being
    /// read for, nor one to be read for while another is.
    fn ready(&self, s: &Session, c: &Client) -> bool {
        match &self.reads.running {
            Some(running) => running.request.client != c.id && c.requests.front().is_some_and(|r| background(s, r).is_none()),
            None => !c.requests.is_empty(),
        }
    }

    /// The next request, of the client whose turn it is.
    fn next(&mut self, s: &Session) -> Option<ControlRequest> {
        let at = self.clients.iter().position(|c| self.ready(s, c))?;
        let mut client = self.clients.remove(at)?;
        let request = client.requests.pop_front();
        if !client.requests.is_empty() {
            self.clients.push_back(client);
        }
        request
    }

    /// Whether requests wait for the owner now, and for how long yet (in milliseconds).
    fn owner_first(&mut self, ctx: &egui::Context, driven: bool) -> Option<f64> {
        let now = now_ms();
        let frame = ctx.cumulative_pass_nr();
        // (A window out of sight draws no frame, and its last input stays where it was.)
        if !driven && self.owner.is_none_or(|(seen, _)| seen != frame) && owner_acts(ctx) {
            self.owner = Some((frame, now));
        }
        let quiet_in = self.owner.map(|(_, at)| self.quiet_ms - (now - at)).filter(|left| *left > 0.0);
        if self.clients.is_empty() || quiet_in.is_none() {
            self.held_since = None;
            return None;
        }
        // (The clock may be set back meanwhile: then the wait is over too.)
        let held = now - *self.held_since.get_or_insert(now);
        if !(0.0..self.held_most_ms).contains(&held) {
            self.held_since = None;
            return None;
        }
        quiet_in.map(|left| left.min(self.held_most_ms - held))
    }

    /// Stop what is being read, and let go of the thread that reads.
    fn halt(&mut self) -> Option<Running> {
        std::mem::take(&mut self.reads).running.take()
    }
}

/// The owner did something in this frame: pressed, typed, scrolled. (Moving the pointer about
/// isn't doing anything.)
fn owner_acts(ctx: &egui::Context) -> bool {
    use egui::Event;
    ctx.input(|i| {
        i.events.iter().any(|e| {
            matches!(
                e,
                Event::PointerButton { .. }
                    | Event::Key { pressed: true, .. }
                    | Event::Text(_)
                    | Event::Paste(_)
                    | Event::Ime(_)
                    | Event::MouseWheel { .. }
                    | Event::Touch { .. }
            )
        })
    })
}

/// The command `req` runs in the background, with its params, as the session `s` is now; `None`
/// for what the window's own thread does.
fn background(s: &Session, req: &ControlRequest) -> Option<(&'static str, Value)> {
    let run = matches!(req.method.as_str(), "engine.execute" | "command");
    let id = if run { req.params.get("command").or_else(|| req.params.get("id")).and_then(Value::as_str)? } else { &req.method };
    let id = IN_BACKGROUND.iter().find(|x| **x == id)?;
    let params = if run { req.params.get("params").cloned().filter(|v| !v.is_null()).unwrap_or(json!({})) } else { req.params.clone() };
    s.reads_in_background(id, &params).then_some((*id, params))
}

/// At each run of the window's logic: what the control channel asked, for as long as a frame has
/// for it.
pub(crate) fn tick(app: &mut MailApp, ctx: &egui::Context) {
    let Some(rx) = app.control_rx.take() else { return };
    // (Out of the window while its requests are run, which take the window whole.)
    let mut queue = std::mem::take(&mut app.control_queue);
    if app.data_removal.is_some()
        && let Some(running) = queue.halt()
    {
        // (As the command itself says it, `MailApp::execute`.)
        let why = tl!("MailCraft's data is being removed").to_string();
        let _ = running.request.reply.send(json!({"ok": false, "error": why}));
    }
    // (Before what came since is taken in: that is asked of the mailbox open now.)
    queue.follow_mailbox(&app.session);
    queue.receive(&rx);
    queue.drop_unwanted(&app.session);
    take_in(app, &mut queue, ctx);
    match queue.owner_first(ctx, app.driven) {
        Some(left) => crate::software::repaint_after(ctx, Duration::from_secs_f64(left.clamp(1.0, HELD_MOST_MS) / 1000.0)),
        None => {
            let slice = mailcraft_engine::time::Stopwatch::start();
            while let Some(request) = queue.next(&app.session) {
                serve(app, &mut queue, ctx, request);
                if slice.so_far().as_secs_f64() * 1000.0 >= queue.slice_ms {
                    break;
                }
                queue.follow_mailbox(&app.session);
                queue.receive(&rx);
                queue.drop_unwanted(&app.session);
            }
            if queue.clients.iter().any(|c| queue.ready(&app.session, c)) {
                ctx.request_repaint();
            }
        }
    }
    app.control_queue = queue;
    app.control_rx = Some(rx);
}

/// Run `request`, or have it read for.
fn serve(app: &mut MailApp, queue: &mut Queue, ctx: &egui::Context, request: ControlRequest) {
    app.held("a request of the control channel", |app| serve_now(app, queue, ctx, request));
}

fn serve_now(app: &mut MailApp, queue: &mut Queue, ctx: &egui::Context, request: ControlRequest) {
    let request = match background(&app.session, &request) {
        Some((id, params)) => match begin(app, queue, ctx, request, id, params, 0) {
            Some(request) => request,
            None => return,
        },
        None => request,
    };
    here(app, ctx, &request);
}

/// Run `request` on the window's thread.
fn here(app: &mut MailApp, ctx: &egui::Context, request: &ControlRequest) {
    match control::handle(app, ctx, request) {
        Outcome::Done(v) => {
            let _ = request.reply.send(v);
        }
        Outcome::Screenshot { path, inline } => app.queue_screenshot(request, path, inline),
        // The owner is asked first; the answer goes back from there.
        Outcome::Pending => {}
    }
}

// ---- in the background ----

/// The thread that reads, and what it is at.
#[derive(Default)]
struct Reads {
    thread: Option<Thread>,
    running: Option<Running>,
    /// Set when the window lets go of the thread: what it is at stops.
    halted: Arc<AtomicBool>,
}

struct Thread {
    jobs: Sender<Job>,
    done: Receiver<Done>,
}

/// The request being read for.
struct Running {
    request: ControlRequest,
    id: &'static str,
    params: Value,
    /// The mailbox as it was when the copy was made ([`Session::rev`](mailcraft_engine::Session::rev)),
    /// and its accounts.
    rev: u64,
    account_ids: Vec<Id>,
    /// How often it was begun again.
    again: u32,
}

struct Job {
    reader: Reader,
    id: &'static str,
    params: Value,
    wake: egui::Context,
}

struct Done {
    answer: Result<Value, String>,
    found: Found,
}

impl Drop for Reads {
    fn drop(&mut self) {
        self.halted.store(true, Ordering::Relaxed);
    }
}

impl Reads {
    /// Hand `job` to the thread, started if there is none; the job again when there can be none.
    fn give(&mut self, job: Job) -> Result<(), Box<Job>> {
        if self.thread.is_none() {
            let (jobs, to_do) = channel();
            let (finished, done) = channel();
            match std::thread::Builder::new().name("agents' reads".into()).spawn(move || work(&to_do, &finished)) {
                Ok(_) => self.thread = Some(Thread { jobs, done }),
                Err(e) => {
                    log::warn!("no thread for what agents read: it is read on the window's own ({e})");
                    return Err(Box::new(job));
                }
            }
        }
        let Some(thread) = &self.thread else { return Err(Box::new(job)) };
        thread.jobs.send(job).map_err(|back| {
            self.thread = None;
            Box::new(back.0)
        })
    }
}

/// The next job, however long it takes to come; nobody having searched for a while, what was
/// brought in for the last search (`kept`) goes.
#[cfg(not(target_arch = "wasm32"))]
fn next_job(jobs: &Receiver<Job>, kept: &mut Bodies) -> Option<Job> {
    match jobs.recv_timeout(KEPT) {
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            *kept = Bodies::default();
            jobs.recv().ok()
        }
        job => job.ok(),
    }
}

/// (The browser has no thread for it, and no clock to wait by.)
#[cfg(target_arch = "wasm32")]
fn next_job(jobs: &Receiver<Job>, _: &mut Bodies) -> Option<Job> {
    jobs.recv().ok()
}

/// The reading thread: one job after another, until the window lets go of it.
fn work(jobs: &Receiver<Job>, finished: &Sender<Done>) {
    let mut kept = Bodies::default();
    loop {
        let Some(job) = next_job(jobs, &mut kept) else { return };
        let Job { mut reader, id, params, wake } = job;
        let bodies = std::mem::take(&mut kept);
        // (The session answers a command's panic itself; this is for what is around it.)
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            reader.bring(bodies);
            let answer = reader.run(id, &params).map_err(|e| e.to_string());
            (answer, reader.finish())
        }));
        let done = match ran {
            Ok((answer, Finished { bodies, found })) => {
                kept = bodies;
                Done { answer, found }
            }
            Err(_) => Done { answer: Err(format!("`{id}` went wrong; nothing was changed")), found: Found::default() },
        };
        let gone = finished.send(done).is_err();
        wake.request_repaint();
        if gone {
            return;
        }
    }
}

/// Begin `request`, command `id` with `params`, in the background. The request again when it is
/// for the window's own thread after all: one that would be refused or asked about is answered
/// there as ever.
fn begin(
    app: &mut MailApp,
    queue: &mut Queue,
    ctx: &egui::Context,
    request: ControlRequest,
    id: &'static str,
    params: Value,
    again: u32,
) -> Option<ControlRequest> {
    app.touch_control();
    app.follow_zone();
    if !may_run(app, &request, id, &params) {
        return Some(request);
    }
    let mut reader = app.session.reader(&params);
    if let Some(allow) = &request.agent {
        reader.for_agent(allow.clone());
    }
    let (asker, halted) = (request.asker.clone(), queue.reads.halted.clone());
    reader.stop_when(move || asker.unwanted() || halted.load(Ordering::Relaxed));
    let running = Running {
        id,
        params: params.clone(),
        rev: app.session.rev(),
        account_ids: app.session.mailbox.account_rows().iter().map(|a| a.id).collect(),
        again,
        request,
    };
    if queue.reads.give(Job { reader, id, params, wake: ctx.clone() }).is_err() {
        return Some(running.request);
    }
    queue.reads.running = Some(running);
    None
}

/// Whether command `id` of `request` runs straight away as the window is now: not while its data
/// is being removed, nor when an agent's would be refused or asked about.
fn may_run(app: &MailApp, request: &ControlRequest, id: &str, params: &Value) -> bool {
    app.data_removal.is_none()
        && app.opening.is_none()
        && crate::encryption::refused_from_outside(app, id, params).is_none()
        && request.agent.as_ref().is_none_or(|allow| crate::agent_gate::runs_now(app, id, params, allow))
}

/// What the reading thread has finished: answered, when it may still be.
fn take_in(app: &mut MailApp, queue: &mut Queue, ctx: &egui::Context) {
    if queue.reads.running.is_none() {
        return;
    }
    let done = match queue.reads.thread.as_ref().map(|t| t.done.try_recv()) {
        Some(Ok(done)) => done,
        Some(Err(TryRecvError::Empty)) => return,
        Some(Err(TryRecvError::Disconnected)) | None => {
            queue.reads.thread = None;
            Done { answer: Err("reading stopped; nothing was changed. Ask again".into()), found: Found::default() }
        }
    };
    let Some(running) = queue.reads.running.take() else { return };
    app.session.take_from_reader(done.found);
    if running.request.asker.unwanted() {
        return;
    }
    // What an agent may read is judged as the window is now, not as it was when it asked: one
    // that may not any more is answered by the gate, as if it had asked only now.
    if !may_run(app, &running.request, running.id, &running.params) {
        return here(app, ctx, &running.request);
    }
    let stands = done.answer.as_ref().map_or(true, |answer| still_there(app, &running, answer));
    if stands {
        let answer = match done.answer {
            Ok(result) => json!({"ok": true, "result": result}),
            Err(e) => json!({"ok": false, "error": e}),
        };
        let _ = running.request.reply.send(answer);
        return;
    }
    if running.again >= MOST_AGAIN {
        let why = "the mailbox changed while it was being read; ask again";
        let _ = running.request.reply.send(json!({"ok": false, "error": why}));
        return;
    }
    let Running { request, id, params, again, .. } = running;
    if let Some(request) = begin(app, queue, ctx, request, id, params, again.saturating_add(1)) {
        here(app, ctx, &request);
    }
}

/// Whether what was read is all still in the mailbox: its accounts, and each message a list
/// names, or the one given. (An account removed, or a message deleted for good, meanwhile isn't
/// told of.)
fn still_there(app: &MailApp, running: &Running, answer: &Value) -> bool {
    let mb = &app.session.mailbox;
    if app.session.rev() == running.rev {
        return true;
    }
    let given = (running.id == "mail.get").then(|| answer.get("id").and_then(Value::as_u64)).flatten();
    running.account_ids.iter().all(|a| mb.account(*a).is_some())
        && given.is_none_or(|id| mb.message(id).is_some())
        && answer
            .get("messages")
            .and_then(Value::as_array)
            .is_none_or(|rows| rows.iter().filter_map(|m| m.get("id").and_then(Value::as_u64)).all(|id| mb.message(id).is_some()))
}
