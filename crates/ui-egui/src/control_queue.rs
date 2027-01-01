// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The requests of the control channel in line for the window, so that it goes on drawing and
//! taking what the owner does between them, however many clients ask, and however much:
//!
//! - What reads the whole mailbox or a very long message (`mail.list` with or without a search, a
//!   folder written out: [`Session::reads_in_background`]) runs on a thread of its own, one at a
//!   time, over a copy of the session made when its turn comes ([`mailcraft_engine::Reader`]).
//!   What an agent may do is judged before it runs, and again when it is answered, on the window
//!   as it is then. A file it was asked to write is written then too, here, and only then.
//! - Everything else (a search made in the window, `view.search`, too) runs on the window's
//!   thread as before, for [`SLICE_MS`] a frame, always at least one and that one to its end; and
//!   not in a moment when the owner is clicking or typing ([`OWNER_QUIET_MS`]), for
//!   [`HELD_MOST_MS`] at most.
//! - Clients take turns, one request each. A client's own run in the order it sent them, each
//!   once the one before is done, so that it finds what that one changed.
//! - At most [`MOST_WAITING`] wait; more are refused at once. Those of a client that has gone are
//!   dropped, and what is being read for it stops; so is a request whose caller's time was up.
//! - A request is taken in ([`control::Ticket::take`]) where it begins to do something: run on the
//!   window's thread, or, what was read apart, answered. Until then its caller that stops waiting
//!   is told that nothing was done, and nothing is.
//! - One that is to write a file ([`writes_a_file`]) is taken in when its reading begins: it may
//!   take longer than its caller waits, who is told that it may still be done, and it is. Only a
//!   client that goes while it waits stops it, or another mailbox.
//! - When another mailbox is opened, what was asked by then is answered with an error, what the
//!   window hadn't taken in yet too: the folders and messages it names are those of the one before
//!   ([`Queue::follow_mailbox`]).

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;

use mailcraft_engine::agent::{FileUse, file_param};
use mailcraft_engine::cmd::ToWrite;
use mailcraft_engine::{Bodies, Finished, Found, IN_BACKGROUND, ReadFrom, Reader, Session};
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
pub(crate) const OWNER_QUIET_MS: f64 = 250.0;

/// But for no longer than this in all, in milliseconds: an owner who writes without a pause
/// doesn't hold agents up for good.
pub(crate) const HELD_MOST_MS: f64 = 1_000.0;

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

    /// Whether what is being read for it is to stop: one that `writes` a file goes on when its time
    /// is up, as its client was told that it might.
    fn stops(&self, writes: bool) -> bool {
        if writes { self.gone() } else { self.unwanted() }
    }
}

/// A number for a client of the control channel: one connection is one client.
pub fn new_client() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// The number of the next request: how many have been made.
static NEXT_NUMBER: AtomicU64 = AtomicU64::new(0);

/// A number for a request, greater than that of every one made before it.
pub(crate) fn new_number() -> u64 {
    NEXT_NUMBER.fetch_add(1, Ordering::SeqCst)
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
    /// The mailbox all of them were asked of ([`Session::openings`]); `None` before the first frame.
    opening: Option<u64>,
    /// The first number of a request asked of it: one before that, wherever it still is, was asked
    /// of another.
    asked_from: u64,
    /// The frame in which the owner last did something, and when.
    owner: Option<(u64, f64)>,
    /// Since when requests wait for the owner.
    held_since: Option<f64>,
    pub(crate) slice_ms: f64,
    pub(crate) quiet_ms: f64,
    pub(crate) held_most_ms: f64,
    /// The clock the owner's quiet is told by, in milliseconds.
    pub(crate) clock: Box<dyn Fn() -> f64>,
}

impl Default for Queue {
    fn default() -> Self {
        Self {
            clients: VecDeque::new(),
            reads: Reads::default(),
            opening: None,
            asked_from: 0,
            owner: None,
            held_since: None,
            slice_ms: SLICE_MS,
            // (A test that says nothing of it doesn't wait for a clock.)
            quiet_ms: if cfg!(test) { 0.0 } else { OWNER_QUIET_MS },
            held_most_ms: HELD_MOST_MS,
            clock: Box::new(now_ms),
        }
    }
}

impl Queue {
    /// Take in what the connections sent, up to a number of requests: what is refused may be
    /// asked again at once, and there is no end to that. Whether there may be more.
    fn receive(&mut self, rx: &Receiver<ControlRequest>) -> bool {
        for _ in 0..MOST_WAITING.saturating_mul(4) {
            let Ok(req) = rx.try_recv() else { return false };
            if req.number < self.asked_from && !of_the_program(&req) {
                another_mailbox(&req);
                continue;
            }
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
        true
    }

    /// When another mailbox has taken the place of the one the requests were asked of, answer them
    /// so, the one being read for too: an id they name may be another message's in this one. What
    /// is still in the channel is told by its number, however much there is, as it is taken in.
    /// What is about the program rather than its mailbox (`app.status`, `app.quit`) stays in line.
    ///
    /// Called before the client that opened it hears that it is open, so that what it asks next
    /// has a number after these.
    pub(crate) fn follow_mailbox(&mut self, s: &Session) {
        let now = s.openings();
        if self.opening.replace(now).is_none_or(|before| before == now) {
            return;
        }
        self.asked_from = NEXT_NUMBER.load(Ordering::SeqCst);
        if let Some(running) = self.halt() {
            another_mailbox(&running.request);
        }
        for client in &mut self.clients {
            client.requests.retain(|r| {
                let stays = of_the_program(r);
                if !stays {
                    another_mailbox(r);
                }
                stays
            });
        }
        self.clients.retain(|c| !c.requests.is_empty());
    }

    /// Drop what nobody waits for: everything of a client that has gone, or whose time is up (it
    /// was told that none of it is carried out, [`control::unanswered`]).
    fn drop_unwanted(&mut self) {
        for client in &mut self.clients {
            client.requests.retain(|r| !r.asker.unwanted());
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
        let now = (self.clock)();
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

    /// All that wait, for a window that closes: what is being read for stops, and is one of them, as
    /// nothing was done for it.
    pub(crate) fn empty(&mut self) -> Vec<ControlRequest> {
        let running = self.halt().map(|running| running.request);
        running.into_iter().chain(std::mem::take(&mut self.clients).into_iter().flat_map(|c| c.requests)).collect()
    }

    /// Stop what is being read, and let go of the thread that reads.
    fn halt(&mut self) -> Option<Running> {
        std::mem::take(&mut self.reads).running.take()
    }
}

/// Whether `req` is about the program, whichever mailbox is open.
fn of_the_program(req: &ControlRequest) -> bool {
    req.method.starts_with("app.")
}

/// Answer `req` that the mailbox it was asked of isn't open any more.
fn another_mailbox(req: &ControlRequest) {
    let _ = req.reply.send(json!({"ok": false, "error": ANOTHER_MAILBOX}));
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
pub(crate) fn background(s: &Session, req: &ControlRequest) -> Option<(&'static str, Value)> {
    let run = matches!(req.method.as_str(), "engine.execute" | "command");
    let id = if run { req.params.get("command").or_else(|| req.params.get("id")).and_then(Value::as_str)? } else { &req.method };
    let id = IN_BACKGROUND.iter().find(|x| **x == id)?;
    let params = if run { req.params.get("params").cloned().filter(|v| !v.is_null()).unwrap_or(json!({})) } else { req.params.clone() };
    // (As `MailApp::execute` takes them: whoever checks an id reads the one that is read by.)
    let params = mailcraft_engine::p::plain_numbers(params);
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
    queue.follow_mailbox(&app.session);
    let mut more = queue.receive(&rx);
    queue.drop_unwanted();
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
                more = queue.receive(&rx);
                queue.drop_unwanted();
            }
            if queue.clients.iter().any(|c| queue.ready(&app.session, c)) {
                ctx.request_repaint();
            }
        }
    }
    if more {
        ctx.request_repaint();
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
    here(app, queue, ctx, &request);
}

/// Take `request` in, if its caller still waits: one that stopped just now was told that it wasn't
/// carried out. (One taken in before stays so.)
fn taken_in(request: &ControlRequest) -> bool {
    let taken = request.ticket().take();
    if !taken {
        log::info!("control: a request whose caller stopped waiting is left alone");
    }
    taken
}

/// Whether command `id` with `params` is to write a file.
fn writes_a_file(id: &str, params: &Value) -> bool {
    matches!(file_param(id), Some((key, FileUse::Writes { .. })) if mailcraft_engine::p::str(params, key).is_some())
}

/// Run `request` on the window's thread, if its caller still waits.
fn here(app: &mut MailApp, queue: &mut Queue, ctx: &egui::Context, request: &ControlRequest) {
    if !taken_in(request) {
        return;
    }
    let before = app.session.last_begun();
    let outcome = control::handle(app, ctx, request);
    queue.follow_mailbox(&app.session);
    match outcome {
        Outcome::Done(v) => {
            app.note_written(request, before, &v);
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
    /// Whether it writes a file ([`writes_a_file`]).
    writes: bool,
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
    read_from: ReadFrom,
    files: Vec<ToWrite>,
}

impl Done {
    /// Nothing but that it went wrong, and `why`.
    fn wrong(why: String) -> Done {
        Done { answer: Err(why), found: Found::default(), read_from: ReadFrom::default(), files: Vec::new() }
    }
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
            Ok((answer, Finished { bodies, found, read_from, files })) => {
                kept = bodies;
                Done { answer, found, read_from, files }
            }
            Err(_) => Done::wrong(format!("`{id}` went wrong; nothing was changed")),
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
/// there as ever. One that writes a file is taken in here, and left alone when its caller stopped
/// waiting.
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
    let params = app.session.naming_selected(id, params);
    if !may_run(app, &request, id, &params) {
        return Some(request);
    }
    let writes = writes_a_file(id, &params);
    if writes && !taken_in(&request) {
        return None;
    }
    let mut reader = app.session.reader(&params);
    if let Some(allow) = &request.agent {
        reader.for_agent(allow.clone());
    }
    let (asker, halted) = (request.asker.clone(), queue.reads.halted.clone());
    reader.stop_when(move || asker.stops(writes) || halted.load(Ordering::Relaxed));
    let running = Running {
        id,
        params: params.clone(),
        rev: app.session.rev(),
        account_ids: app.session.mailbox.account_rows().iter().map(|a| a.id).collect(),
        again,
        writes,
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
            Done::wrong("reading stopped; nothing was changed. Ask again".into())
        }
    };
    let Some(running) = queue.reads.running.take() else { return };
    app.session.take_from_reader(done.found);
    if running.request.asker.stops(running.writes) {
        return;
    }
    // What an agent may read is judged as the window is now, not as it was when it asked: one
    // that may not any more is answered by the gate, as if it had asked only now.
    if !may_run(app, &running.request, running.id, &running.params) {
        return here(app, queue, ctx, &running.request);
    }
    if still_there(app, &running, &done.read_from) {
        // (Its caller may have been told just now that nothing was done.)
        if !taken_in(&running.request) {
            return;
        }
        // (A file is written only now, when it is certain that this is the answer.)
        let written = |result| done.files.into_iter().try_for_each(ToWrite::write).map(|()| result).map_err(|e| e.to_string());
        let answer = match done.answer.and_then(written) {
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
        here(app, queue, ctx, &request);
    }
}

/// Whether what was read is all still in the mailbox: its accounts, and each message, contact,
/// appointment and task the answer was made from. (An account removed, or a message deleted for
/// good, meanwhile isn't told of, nor is it in a file or a print.)
fn still_there(app: &MailApp, running: &Running, read_from: &ReadFrom) -> bool {
    let mb = &app.session.mailbox;
    app.session.rev() == running.rev || (running.account_ids.iter().all(|a| mb.account(*a).is_some()) && read_from.all_in(mb))
}
