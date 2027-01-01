// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What an agent may do through the window (`mailcraft-cli mcp --connect`): the bridge marks
//! every request it sends as an agent's (`ControlRequest::agent`, with what the owner allowed it
//! in advance), and those go through [`mailcraft_engine::agent`]'s gate here. A command that is
//! not for agents, or names a file, is refused; one that needs the owner is asked about in a
//! question over the window ("An agent wants to send …"), whose default answer is no. It runs
//! only on the owner's yes; nobody's answer within [`WAIT_MS`] is a no, and one that waited behind
//! another question and comes up with less left has [`LEAST_MS`] from then, up to [`LAST_MS`]. The
//! main window, where the question is, is asked to come forward for each question, and no other
//! window (a message's, an appointment's, the calendar's) is made while one is up, unless it has
//! something to save or send, or keeps MailCraft from quitting (`windows::show_native`, #2233). The
//! question is held for [`HOLD`] once it is on the screen, after the main window comes forward or
//! gets the keyboard, and while keys and clicks keep coming, so that a run of keys meant for where
//! the owner was working answers it neither yes nor no; after a second with none, the keys that
//! answered it before do again. While a question is up, no input from the control channel reaches
//! the window.
//! Other agent commands still run, and the yes reaches only what the question showed
//! ([`agent::bind`], kept in the question's own record with the windows as they were): what
//! changed meanwhile makes it do nothing.

use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::Sender;

use egui::vec2;
use mailcraft_engine::agent::{self, Class, Unanswered, Verdict};
use serde_json::{Value, json};

use crate::MailApp;
use crate::control::{ControlRequest, Outcome};
use crate::theme::{Tokens, semibold};
use crate::widgets::primary_button;

/// How long a question waits for the owner, from when the window took the agent's request in, but
/// never past [`LAST_MS`] from when the request was made: the window may take it in late (a frame
/// can come late while the window is busy). One that waited behind another and comes up with less
/// than [`LEAST_MS`] left gets that long from then, up to the same [`LAST_MS`].
pub const WAIT_MS: f64 = 50_000.0;

/// How long a question that comes up with less time left has from when it comes up, up to
/// [`LAST_MS`] (#2233). Questions wait one behind another only when they come from two or more
/// connections (two agents, say): the control channel reads a connection's next request once the
/// last one is answered. One that waited could come up with less time left than it is held
/// ([`HOLD`]), or little more, and run out before the owner could answer it.
pub const LEAST_MS: f64 = 10_000.0;

/// The latest a question runs out, from when its request was made ([`ControlRequest::made`]): five
/// seconds before the control channel stops waiting for the answer
/// ([`crate::control::ANSWER_WAIT`]), so that the agent has the owner's answer, or the no, and not
/// a "timeout" with the question still up. The five seconds are for the frame that sends the no,
/// which the window asks for when the first question runs out, whether it is drawn ([`show`]) or
/// not ([`tick`]). Questions run out by the clock the control channel waits by
/// ([`crate::control::clock_ms`]), which setting the computer's time doesn't move.
pub const LAST_MS: f64 = crate::control::ANSWER_WAIT.as_secs_f64() * 1000.0 - 5_000.0;

/// Most questions waiting at once.
const MOST: usize = 8;

/// How long, in seconds, a question can't be answered once it is on the screen, after it comes
/// forward or its window gets the keyboard (from the system, or through an agent's `ui.focus`),
/// and after each key (copy, cut and paste included) or click that may have come meanwhile
/// (#2233): none of its buttons, Don't with the yes, can be pressed, and Enter and Escape don't
/// say no. The system gives the main window the keyboard when it comes forward, the owner having
/// done nothing, so keys and clicks meant for where they were working reach the question: a Space
/// could say yes, and an Enter for a new line or an Escape for a list could say no, after which
/// the bridge's `send_message` closes the agent's message. A second is longer than the gap between
/// keys of someone typing on at more than 12 words a minute (five characters a word, worked out),
/// and short beside the time it takes to read the question. It stops only keys that keep coming:
/// after a second with no key or click, Enter and Escape say no, and Shift+Tab then Space (or
/// Shift+Enter, Cmd+Return) says yes, as they always have when the owner was in the main window.
pub const HOLD: f64 = 1.0;

/// A question for the owner about what an agent wants.
pub struct Asking {
    pub id: String,
    pub params: Value,
    pub class: Class,
    /// What else it needs, which the question names and a yes covers ([`agent::also`], #473).
    also: Vec<Class>,
    /// The messages an undo or redo would take away, which the question names, and the steps
    /// as they were when it was asked ([`mailcraft_engine::Session::undo_steps_moved`], #473).
    taken: HashSet<u64>,
    steps: u64,
    /// The contacts, events, tasks, calendars and categories it would take away
    /// ([`mailcraft_engine::Session::undo_takes`]): a yes reaches none that came since.
    items: HashSet<String>,
    /// What it would do, after "An agent wants to".
    pub what: String,
    allow: Vec<Class>,
    reply: Sender<Value>,
    /// When it runs out, by [`crate::control::clock_ms`].
    deadline: f64,
    /// The latest it runs out ([`LAST_MS`] after its request was made).
    last: f64,
    /// It is up, at the front of the line: from the start, or since those before it were answered
    /// or ran out ([`expire`], which gave it [`LEAST_MS`] from that moment if it had less left, up
    /// to `last`).
    up: bool,
    /// The mailbox it is about (`Session::openings`): its ids are that mailbox's (#503).
    opening: u64,
    /// The messages a Delete or Move names, with the folder each was in when the owner was asked
    /// (#503).
    counted: Vec<(u64, u64)>,
    /// What the message a `compose.send` would send is warned about (#509): asked about every
    /// time, whatever the agent was allowed, and answered by the owner alone.
    pub warnings: Vec<mailcraft_model::send_warnings::SendWarning>,
    /// The recipient lines of the message a `compose.send` would send, as the owner was asked
    /// about them: a yes doesn't send to others (#509).
    recipients: Value,
    /// What the question showed, kept here and never in the agent's params: the yes reaches that
    /// alone ([`agent::bind`], AU3-24).
    shown: agent::bind::Shown,
    /// And the windows as it saw them (AU3-20).
    windows: crate::windows::Seen,
    /// What the save or the send of an appointment's window would leave: a yes is to all of it,
    /// also what the question doesn't say (#2233). Kept here, and never in the agent's params.
    saves: Option<crate::forms::Saves>,
    /// The main window, where it is drawn, was asked to come forward for it, while not minimized
    /// ([`hold`], #2233).
    raised: bool,
    /// And while it was covered, when nothing was drawn ([`tick`]).
    called: bool,
    /// The frame of the main window it was first drawn in ([`egui::Context::cumulative_frame_nr`]):
    /// it is on the screen from the next one.
    drawn_in: Option<u64>,
    /// Until when it can't be answered, by egui's clock, in seconds ([`HOLD`]). None until it is
    /// on the screen, and held until then: an Enter or Escape can come to it before it is drawn,
    /// in the frame after a click answered the one before (the question's layer is still on top).
    held_until: Option<f64>,
}

impl Asking {
    /// The agent's answer.
    pub(crate) fn answer(&self, v: Value) {
        let _ = self.reply.send(v);
    }
}

/// The owner's answer to an agent's question.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    No,
    Yes,
    /// Yes, with the people outside the organisation moved to Bcc first (a send warned about them).
    MoveToBcc,
}

/// The questions waiting, the first one on screen.
pub type Questions = VecDeque<Asking>;

fn ok(v: Value) -> Outcome {
    Outcome::Done(json!({"ok": true, "result": v}))
}

fn err(e: impl std::fmt::Display) -> Outcome {
    Outcome::Done(json!({"ok": false, "error": e.to_string()}))
}

/// A request from an agent: `Some` when the gate settles it (refused, asked about, or run
/// here), `None` when it goes on as anybody's (looking, a screenshot into the answer).
pub fn screen(app: &mut MailApp, req: &ControlRequest, allow: &[Class]) -> Option<Outcome> {
    // The gate reads the mailbox, and the windows, as the command will find them: requests are
    // handled before the frame follows the zone, and the computer may have been carried to
    // another since the last one (#1674; `Session::run` settles it before anything else).
    app.follow_zone();
    // What an Encrypted message opened to is for the owner's eyes: a picture of the window is not
    // given to an agent while one is on screen (#30 part 6, R23).
    if req.method == "ui.screenshot" && app.decrypted_on_screen() {
        return Some(err(tl!(
            "an Encrypted message is open in the window: its text isn't shown to agents, so there is no screenshot until it is closed"
        )));
    }
    // Whatever an agent does is not the owner's choice of a message (`owner_chose`).
    app.touch_control();
    screen_request(app, req, allow)
}

fn screen_request(app: &mut MailApp, req: &ControlRequest, allow: &[Class]) -> Option<Outcome> {
    let p = &req.params;
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    match req.method.as_str() {
        "engine.commands" | "mailbox.inspect" | "ui.inspect" | "ui.alerts" | "ui.parity" | "ui.resize" | "ui.focus" | "app.status" => None,
        "ui.screenshot" if given("path") => Some(err("agents don't name files: the screenshot comes back in the answer (leave out `path`)")),
        "ui.screenshot" => None,
        "ui.click" | "ui.move" | "ui.drag" | "ui.key" | "ui.text" => {
            if !allow.contains(&Class::Input) {
                Some(err(format!(
                    "clicking and typing in the window needs the owner: {}. Only the owner can let an agent do this, by starting the bridge with `mailcraft-cli mcp --allow input`",
                    Class::Input.what()
                )))
            } else if !app.asking.is_empty() {
                Some(err("the owner is being asked something: no input reaches the window until they answer"))
            } else {
                None
            }
        }
        "engine.execute" | "command" => {
            let id = p.get("command").or_else(|| p.get("id")).and_then(Value::as_str).unwrap_or("").to_string();
            let params = p.get("params").cloned().filter(|v| !v.is_null()).unwrap_or(json!({}));
            Some(gate(app, req, &id, params, allow))
        }
        "app.quit" | "auth" | "ui.minimize" => Some(err(format!("`{}` isn't available to agents", req.method))),
        other => Some(gate(app, req, other, p.clone(), allow)),
    }
}

fn gate(app: &mut MailApp, req: &ControlRequest, id: &str, params: Value, allow: &[Class]) -> Outcome {
    // (With its numbers as the command will read them: `MailApp::execute`.)
    let params = as_the_window_has_it(app, id, mailcraft_engine::p::plain_numbers(params));
    if let Some(why) = overwrites(app, id, &params) {
        return err(why);
    }
    // A send warning is the owner's to answer, every time (#509).
    let (params, warnings) = crate::send_warnings::for_agent(app, id, params);
    match agent::check(&app.session, id, &params, allow) {
        // A read of a message of which only the server's preview is here waits for it to be
        // downloaded, and is answered then (`graph_fetch::agents`).
        Verdict::Run if warnings.is_empty() => match crate::graph_fetch::agents::wait(app, &req.reply, id, &params, allow) {
            Some(waits) => waits,
            None => run(app, id, params, allow, None),
        },
        Verdict::Run => {
            let what = agent::describe(&app.session, id, &params);
            if what.chars().count() > agent::MAX_QUESTION {
                return err(format!(
                    "`{id}` is too large to show the owner in a question, and the owner is never asked about what they can't read in full: do it in smaller steps"
                ));
            }
            queue(app, req, id, params, (Class::Send, what), allow, warnings)
        }
        Verdict::Refuse(why) => err(why),
        Verdict::Ask(class, what) => queue(app, req, id, params, (class, what), allow, warnings),
    }
}

/// Put the question about what an agent wants in line for the owner.
fn queue(
    app: &mut MailApp,
    req: &ControlRequest,
    id: &str,
    mut params: Value,
    (class, what): (Class, String),
    allow: &[Class],
    warnings: Vec<mailcraft_model::send_warnings::SendWarning>,
) -> Outcome {
    if app.asking.len() >= MOST {
        return err("too many questions are waiting for the owner; nothing was done");
    }
    // The message asked about is the one that goes, whichever is current when the owner answers.
    if id == "compose.send" && params.is_null() {
        params = json!({});
    }
    if id == "compose.send"
        && params.get("compose").is_none()
        && let (Some(compose), Some(map)) = (app.session.compose_id(), params.as_object_mut())
    {
        map.insert("compose".into(), json!(compose));
    }
    let Some(shown) = agent::bind::Shown::new(&app.session, id, &params, &what) else {
        return err(format!("`{id}` isn't available to agents: what it acts on can't be shown to the owner"));
    };
    let counted = match counted(app, id, &params) {
        Ok(counted) => counted,
        Err(why) => return err(why),
    };
    let also = agent::also(&app.session, id, &params, class);
    let (taken, items) = undo_takes(app, id);
    let steps = app.session.undo_steps_moved();
    let recipients = if id == "compose.send" { crate::send_warnings::snapshot(app, &params) } else { Value::Null };
    let saves = crate::windows::event_window_saves(app, id, &params);
    let up = app.asking.is_empty();
    let (now, last) = (crate::control::clock_ms(), req.made + LAST_MS);
    app.asking.push_back(Asking {
        id: id.to_string(),
        recipients,
        counted,
        params,
        class,
        also,
        taken,
        steps,
        items,
        what,
        allow: allow.to_vec(),
        reply: req.reply.clone(),
        deadline: (now + WAIT_MS).min(last),
        last,
        up,
        opening: app.session.openings(),
        warnings,
        shown,
        windows: crate::windows::seen(app),
        saves,
        raised: false,
        called: false,
        drawn_in: None,
        held_until: None,
    });
    // (Taken in so late that it has run out, it is never drawn: nothing for the owner to come to.)
    if now < last {
        attention(app);
    }
    Outcome::Pending
}

/// A question came while the window is minimized or another program is in front: the taskbar
/// says so until the owner comes to it, for the question is drawn only in the window.
fn attention(app: &MailApp) {
    let Some(ctx) = &app.ctx else { return };
    let away = ctx.input(|i| {
        let v = i.viewport();
        v.minimized == Some(true) || v.focused == Some(false)
    });
    if away {
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Critical));
    }
}

/// From the main window's `logic`, once the control channel's requests are taken in: questions
/// that ran out are a no ([`expire_unshown`]), and a frame is asked for when the first left runs
/// out. eframe runs `logic` alone while nothing of MailCraft's is on screen (the main window
/// minimized, in the tray or covered, and no window of its own), when [`show`] doesn't run: the
/// agent is still to have the no before the control channel stops waiting ([`LAST_MS`]), and one
/// connection's question is to be gone before that connection's next request comes (#2233). In
/// a frame that draws the question, `logic` runs first, so a question that ran out is gone before
/// [`keys`] could ask the main window forward for it. A main window that is covered is asked
/// forward from here, once for each question: [`hold`] would ask only once it is drawn again.
pub(crate) fn tick(app: &mut MailApp, ctx: &egui::Context) {
    let now = crate::control::clock_ms();
    if let Some(ends) = expire_unshown(app, now) {
        ctx.request_repaint_after(std::time::Duration::try_from_secs_f64((ends - now) / 1000.0).unwrap_or_default());
    }
    // (`raised` is left to `hold`: a program hidden on macOS counts as covered too, and the system
    // doesn't bring its windows forward.)
    if crate::windows::main_is_covered(ctx)
        && let Some(a) = app.asking.front_mut().filter(|a| !a.raised)
        && !std::mem::replace(&mut a.called, true)
    {
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
    }
}

/// `params` with what the window would lose (`unsaved`), as it has it now and never as the agent
/// says (#494): an appointment, a contact or a task with changes that aren't saved, in the dialog
/// that `ui.closeDialog` closes or `ui.dialog` puts another in place of, or in a window of its
/// own that `ui.closeWindow` closes, that another mailbox in view (`file.new`, `file.open`)
/// closes, or that closes with its appointment when that is taken away. And with the appointment
/// that `ui.eventWindow` would save or send (`item`: its title and when it is) and the people it
/// would write to (`attendees`), which the question names (#2233).
fn as_the_window_has_it(app: &MailApp, id: &str, mut params: Value) -> Value {
    if id == "ui.eventWindow" && params.is_object() {
        let saves = crate::windows::event_window_saves(app, id, &params).unwrap_or_default();
        (params["attendees"], params["item"]) = (json!(saves.people), saves.item);
    }
    let removes = matches!(id, "calendar.delete" | "calendar.removeCalendar" | "edit.undo" | "edit.redo")
        || (id == "calendar.paste" && params.get("cut").and_then(Value::as_bool) == Some(true));
    if !removes && !matches!(id, "ui.closeDialog" | "ui.dialog" | "ui.closeWindow" | "file.new" | "file.open") {
        if let Some(fields) = params.as_object_mut() {
            fields.remove("unsaved");
        }
        return params;
    }
    if !params.is_object() {
        params = json!({});
    }
    let closes = id == "ui.closeDialog" || params.get("name").and_then(Value::as_str).is_some_and(|n| crate::sync_panel::Panel::named(n).is_none());
    let unsaved = match &app.dialog {
        _ if id == "ui.closeWindow" => crate::windows::closing_unsaved(app, &params),
        _ if matches!(id, "file.new" | "file.open") => crate::windows::replacing_unsaved(app),
        _ if removes => crate::windows::removing_unsaved(app, id, &params),
        Some(crate::dialogs::Dialog::Form(form)) if closes => form.unsaved(),
        _ => None,
    };
    if let Some(fields) = params.as_object_mut() {
        fields.remove("unsaved");
        if let Some(unsaved) = unsaved {
            fields.insert("unsaved".into(), unsaved);
        }
    }
    params
}

/// Why an agent's command can't run at all while the owner is changing what it would overwrite
/// or take away (#494): what the owner typed in an appointment's window (`ui.openWindow` of
/// another time proposed, `ui.eventWindow` closing the recurrence they are filling in), or the
/// appointment, contact or task they are changing in the dialog, which another mailbox in view
/// takes away too; or the draft of the message the owner is writing, as an undo or a redo would
/// put it back. Nothing in the window can be asked about it: the form stays whatever the answer. (What takes away a mailbox or the steps to undo is refused here, before it runs:
/// `Session::run` puts back the mailbox of a command it refuses, not the rest.) A New or Open
/// that would wait for the mailbox to be saved first is refused too: it would run later, when
/// the owner may be writing.
fn overwrites(app: &MailApp, id: &str, params: &Value) -> Option<String> {
    if crate::windows::overwrites_unsaved(app, id, params) {
        return Some(format!(
            "`{id}` would overwrite what the owner typed in an appointment's window and hasn't saved; nothing was done. Try again once the owner has saved or closed it"
        ));
    }
    // The draft of the message the owner is writing, put back as it was before a later save or
    // taken away: the message would then be "in Drafts" without what was written since.
    let redo = id == "edit.redo";
    if matches!(id, "edit.undo" | "edit.redo")
        && app.session.all_composing().filter(|c| c.owner_changed).any(|c| c.draft.is_some_and(|d| app.session.undo_changes_message(redo, d)))
    {
        return Some(format!(
            "`{id}` would put back an earlier draft of the message the owner is writing, or take it away; nothing was done. Try again once the owner has closed the message"
        ));
    }
    if matches!(id, "file.new" | "file.open") && app.waits_for_save() {
        return Some(format!("`{id}` would wait for the mailbox to be saved first; nothing was done. Try again in a moment"));
    }
    // (A form is set aside while the command runs, so that the command itself wouldn't see it.)
    if crate::windows::takes_the_dialog(app, id) {
        return Some(format!("`{id}` would close the window that has a dialog open; nothing was done. Try again once the owner has closed it"));
    }
    let item = changing_in_the_dialog(app)?;
    (matches!(id, "file.new" | "file.open") || crate::windows::takes_away(app, id, params, item)).then(|| {
        format!(
            "`{id}` would take away what the owner is changing in the dialog and hasn't saved; nothing was done. Try again once the owner has saved or closed it"
        )
    })
}

/// The appointment, contact or task the owner is changing in the dialog, with changes that
/// aren't saved.
fn changing_in_the_dialog(app: &MailApp) -> Option<mailcraft_model::Id> {
    match &app.dialog {
        Some(crate::dialogs::Dialog::Form(form)) if form.changed() => form.editing(),
        _ => None,
    }
}

/// Run for an agent: what the command does is held to `allow` (`Session::agent`). A form in the
/// dialog with changes the owner hasn't saved stays where it is (#494): set aside while the
/// command runs, it comes back after it, and a dialog the command opened in its place isn't
/// shown. (Closing it, or another dialog in its place, was asked about: `unsaved`.) Nor does the
/// command take away an appointment the owner is changing: in that form, or in a window unless
/// the owner said yes to what the window would lose (`unsaved`).
/// `only`: of a folder's messages and folders, the command takes none but these (the owner's yes, AU3-24).
pub(crate) fn run(app: &mut MailApp, id: &str, params: Value, allow: &[Class], only: Option<agent::bind::Only>) -> Outcome {
    // Encrypt is turned off for a message only by the owner's own hand (#30 part 7): an agent's
    // command is refused here too, on whatever path it reached here (CodeRabbit on #1116).
    if let Some(e) = crate::encryption::refused_from_outside(app, id, &params) {
        return err(e);
    }
    let said_yes = params.get("unsaved").is_some_and(|v| !v.is_null());
    let asked = said_yes && (matches!(id, "ui.closeDialog" | "ui.dialog") || id == "ui.closeWindow" && crate::windows::closes_dialog(app, &params));
    let owners = match &app.dialog {
        Some(crate::dialogs::Dialog::Form(form)) if form.changed() && !asked => app.dialog.take(),
        _ => None,
    };
    let mut changing = if said_yes { Vec::new() } else { crate::windows::changing_events(app) };
    // (A question names windows only, never the form set aside.)
    if let Some(crate::dialogs::Dialog::Form(form)) = &owners
        && let Some(item) = form.editing()
    {
        changing.push(item);
    }
    app.session.agent = Some(allow.to_vec());
    app.session.owner_changing = changing;
    app.session.only_shown = only;
    let owner = app.windows.dialog_for;
    let r = app.execute(id, params);
    // (The owner said yes to this one already.)
    if asked && id == "ui.dialog" && r.is_ok() {
        app.show_next_dialog();
    }
    app.session.agent = None;
    app.session.owner_changing = Vec::new();
    app.session.only_shown = None;
    if let Some(form) = owners {
        // The form was only set aside. A dialog the command opened is not shown, and the form
        // is still the one its window had open.
        let opened = app.dialog.replace(form);
        if let Some(owner) = owner {
            app.windows.claim_dialog(owner);
        }
        if let Some(opened) = opened {
            return err(format!(
                "`{id}` ran, but the dialog \"{}\" it opened would have taken the place of a form the owner is filling in and hasn't saved: the form stays, and that dialog wasn't shown. Try again once the owner has closed the form",
                opened.name()
            ));
        }
    }
    match r {
        Ok(v) => ok(v),
        Err(e) => err(e),
    }
}

/// The messages an agent's Delete or Move names (`ids` or `id`, which it must: [`agent::NEEDS_IDS`])
/// and the folder each is in, as the owner is asked about them (#503). One that isn't in the
/// mailbox is refused, never asked about: a message that comes in meanwhile, or one an undo puts
/// back, could take its id, and the yes would reach a message the owner wasn't shown.
fn counted(app: &MailApp, id: &str, params: &Value) -> Result<Vec<(u64, u64)>, String> {
    if !matches!(id, "mail.delete" | "mail.deletePermanently" | "mail.move") {
        return Ok(Vec::new());
    }
    let mb = &app.session.mailbox;
    let named = mailcraft_engine::p::ids_strict(params).ok().flatten().unwrap_or_default();
    named
        .into_iter()
        .map(|m| {
            mb.message(m).map(|x| (m, x.folder)).ok_or_else(|| format!("`{id}` names message {m}, which isn't in the mailbox: nothing was done"))
        })
        .collect()
}

/// `params` with only those of the `counted` messages that are still in the folder they were
/// counted in: one moved meanwhile (on another device, which a Send/Receive brings while the
/// question is open) or gone is left out, as the window's own question does (#503). None when none
/// is left.
fn still_where_counted(app: &MailApp, counted: &[(u64, u64)], mut params: Value) -> Option<Value> {
    if counted.is_empty() {
        return Some(params);
    }
    let mb = &app.session.mailbox;
    let kept: Vec<u64> = counted.iter().filter(|(m, f)| mb.message(*m).is_some_and(|x| x.folder == *f)).map(|(m, _)| *m).collect();
    if kept.is_empty() {
        return None;
    }
    if kept.len() < counted.len() {
        let map = params.as_object_mut()?;
        map.remove("id");
        map.insert("ids".into(), json!(kept));
    }
    Some(params)
}

/// The messages, and the contacts and the like, an agent's undo or redo would take away (none
/// for any other command), as sets: an undo of a large import is looked up in, not walked.
fn undo_takes(app: &MailApp, id: &str) -> (HashSet<u64>, HashSet<String>) {
    match id {
        "edit.undo" | "edit.redo" => {
            let (taken, items) = app.session.undo_takes(id == "edit.redo");
            (taken.into_iter().collect(), items.into_iter().collect())
        }
        _ => (HashSet::new(), HashSet::new()),
    }
}

/// The owner's yes or no to the question on screen.
pub fn answer(app: &mut MailApp, yes: bool) {
    answer_with(app, if yes { Answer::Yes } else { Answer::No });
}

/// Tells the owner that a yes did nothing: it was to something else than there is now.
pub(crate) fn say_it_changed(app: &mut MailApp) {
    app.status(tl!("Nothing was done: what the agent asked about changed after you were asked."));
}

/// The owner's answer to the question on screen.
pub fn answer_with(app: &mut MailApp, said: Answer) {
    let Some(a) = app.asking.pop_front() else { return };
    // (Asked again of the mailbox the command will run on, as `screen` asks.)
    app.follow_zone();
    // (What an agent asked for, run on the owner's yes, is still the agent's doing.)
    app.touch_control();
    let out = if a.opening != app.session.openings() {
        err(format!("another mailbox was opened before the owner answered about `{}`: nothing was done", a.id))
    } else if said != Answer::No {
        // Asked again: what it would do may have changed while the question was up. So may what
        // the window would lose: another form than the one named isn't lost on this yes.
        let params = as_the_window_has_it(app, &a.id, a.params.clone());
        let Some(params) = still_where_counted(app, &a.counted, params) else {
            let out = err(format!("what `{}` was asked about has gone or moved since the owner was asked: nothing was done", a.id));
            if let Outcome::Done(v) = out {
                let _ = a.reply.send(v);
            }
            return;
        };
        let lost = params.get("unsaved").filter(|u| !u.is_null());
        let other = lost.is_some() && lost != a.params.get("unsaved");
        let verdict = agent::answered(&app.session, &a.id, &params, &a.allow, a.class);
        // What else it needs now, which the yes covers only when the question named it (#473).
        let also = agent::also(&app.session, &a.id, &params, a.class);
        // Nor does it cover another step than the one asked about, or other messages, drafts,
        // contacts and the like than the question named.
        let undoing = matches!(a.id.as_str(), "edit.undo" | "edit.redo");
        let more = also.iter().any(|c| !a.also.contains(c) && !a.allow.contains(c))
            || {
                let (taken, items) = undo_takes(app, &a.id);
                !taken.is_subset(&a.taken) || !items.is_subset(&a.items)
            }
            || (undoing && (app.session.undo_steps_moved() != a.steps || agent::describe(&app.session, &a.id, &params) != a.what));
        // Nor anything but what the question showed (AU3-24): what the command would take from the
        // window, what it names, and the windows, as they were. (An appointment's window is held
        // to all it would save, also what the question has no room for or doesn't say.)
        let saves = crate::windows::event_window_saves(app, &a.id, &params);
        let reach = if crate::windows::seen(app) != a.windows || saves != a.saves {
            Err(format!("the windows `{}` was asked about have changed since the owner was asked: nothing was done. Ask the owner again", a.id))
        } else {
            a.shown.check(&app.session, &a.id, &params)
        };
        let mut allow = a.allow.clone();
        allow.push(a.class);
        allow.extend(also);
        match verdict {
            _ if other => err(format!("what `{}` would close without saving has changed since the owner was asked; nothing was done", a.id)),
            _ if more => err(format!("`{}` would now do more than the owner was asked about; nothing was done", a.id)),
            _ if let Some(why) = overwrites(app, &a.id, &params) => err(why),
            _ if let Err(why) = &reach => {
                say_it_changed(app);
                err(why)
            }
            // The owner's answer to the send warnings they were shown, and only to those (#509).
            Verdict::Run if a.id == "compose.send" => {
                let only = match reach {
                    Ok(agent::bind::Reach::Only(only)) => Some(only),
                    _ => None,
                };
                match crate::send_warnings::answered_for_agent(app, (&a.warnings, &a.recipients), params, said == Answer::MoveToBcc) {
                    Ok(params) => run(app, &a.id, params, &allow, only),
                    Err(why) => err(why),
                }
            }
            Verdict::Run => {
                let only = match reach {
                    Ok(agent::bind::Reach::Only(only)) => Some(only),
                    _ => None,
                };
                // (An appointment's window saves or sends when it is next drawn: that yes is for
                // the same then too.)
                let window = saves.map(|saves| (params.clone(), saves));
                let out = run(app, &a.id, params, &allow, only);
                if let (Some((params, saves)), Outcome::Done(done)) = (window, &out)
                    && done.get("ok").and_then(Value::as_bool) == Some(true)
                {
                    crate::windows::agreed(app, &params, saves);
                }
                out
            }
            Verdict::Refuse(why) => err(why),
            Verdict::Ask(..) => err(format!("`{}` would now do more than the owner was asked about; nothing was done", a.id)),
        }
    } else {
        err(format!("the owner said no to `{}`: nothing was done", a.id))
    };
    if let Outcome::Done(v) = out {
        let _ = a.reply.send(v);
    }
}

/// Another mailbox took the place of the one asked about: the questions go with it, unanswered,
/// since what they name are that mailbox's messages (#503).
pub fn forget(app: &mut MailApp) {
    for a in app.asking.drain(..) {
        let _ = a
            .reply
            .send(json!({"ok": false, "error": format!("another mailbox was opened before the owner answered about `{}`: nothing was done", a.id)}));
    }
}

/// Questions nobody answered by `now` ([`crate::control::clock_ms`]) are a no. One that comes up
/// here, those before it answered or run out, with less than [`LEAST_MS`] left, has that long from
/// `now`, up to [`LAST_MS`] after its request was made: it may have spent most of its own time
/// waiting behind them (#2233). [`show`] asks this before it draws the question, so a question
/// comes up here in the frame that first draws it.
pub fn expire(app: &mut MailApp, now: f64) {
    while let Some(a) = app.asking.front_mut() {
        if !std::mem::replace(&mut a.up, true) {
            a.deadline = a.deadline.max((now + LEAST_MS).min(a.last));
        }
        if now < a.deadline {
            return;
        }
        ran_out(app);
    }
}

/// [`expire`] without bringing a question up: one that is up runs out at its time, and one that
/// hasn't come up yet only at the latest ([`LAST_MS`]), since it is given more time once it is
/// drawn and not before. When the first question left runs out, if there is one.
pub fn expire_unshown(app: &mut MailApp, now: f64) -> Option<f64> {
    while let Some(a) = app.asking.front() {
        let ends = if a.up { a.deadline } else { a.last };
        if now < ends {
            return Some(ends);
        }
        ran_out(app);
    }
    None
}

/// Nobody answered the first question in time: the agent is told no.
fn ran_out(app: &mut MailApp) {
    if let Some(a) = app.asking.pop_front() {
        let error = format!("the owner didn't answer about `{}` in time: nothing was done", a.id);
        a.answer(json!({"ok": false, "error": error, "reason": Unanswered::OwnerSilent.as_str()}));
    }
}

/// The buttons: going ahead, and not (the default). A rule made, edited or switched on asks as a delete
/// does, and answering it deletes nothing yet: Delete would read as getting rid of that rule
/// (#566). One made from a message does: it runs at once on the mail from that sender.
pub(crate) fn verbs(class: Class, id: &str) -> (&'static str, &'static str) {
    match class {
        Class::Send => (tl!("Send"), tl!("Don't Send")),
        Class::Delete if matches!(id, "rules.add" | "rules.edit" | "rules.keepOnServer" | "rules.enable" | "rules.move") => {
            (tl!("Allow"), tl!("Don't Allow"))
        }
        Class::Delete => (tl!("Delete"), tl!("Don't Delete")),
        _ => (tl!("Allow"), tl!("Don't Allow")),
    }
}

/// The question's layer: a modal one, over everything.
fn layer() -> egui::LayerId {
    crate::keys::modal_layer(egui::Id::unique("agent-asks"))
}

/// Enter or Escape answers no to the agent's question. It is on top of everything, so nothing
/// under the question gets the same key, its repeats included (#393, #406). Only a new press
/// answers, once the question was on the screen: not a key that was already held down when it
/// came up, nor one pressed before it was drawn, nor one that may have come while the question is
/// held ([`HOLD`], #2233). That one is still the question's, so nothing under the question gets it
/// either, but it says nothing, and holds the question a second more, as any key does. Nor does
/// anything under it get another key while it is held.
pub fn keys(app: &mut MailApp, ctx: &egui::Context) {
    if app.asking.is_empty() {
        return;
    }
    // (This frame's keys count first: one that came while it held holds it again.)
    let held = hold(app, ctx);
    // (Not a button of the question either: the next question's would be pressed with it.)
    let (enter, escape) = (crate::keys::take_enter_out(ctx, layer()), crate::keys::take_escape(ctx, layer()));
    let said_no = (enter || escape) && !held;
    if said_no {
        answer(app, false);
    }
    // The frame's other keys were pressed with the question on screen: none reaches what is under
    // it (Delete with the Escape that says no; #503). While it is held no button of it takes one,
    // and the lists and the calendar under it would (Space ticks a task off). In the frame that
    // first draws it they are still for where the owner is typing.
    if said_no || (held && ctx.memory(|m| m.top_modal_layer()) == Some(layer())) {
        ctx.input_mut(|i| i.events.retain(|e| !typed(e)));
    }
}

/// Whether `e` is from the keyboard. Cmd+C, X and V (and the keys that are the same elsewhere) come
/// as a copy, cut or paste and not as a key (egui-winit, and `paste_keys` under Wayland), and text
/// from an input method as its own event.
fn typed(e: &egui::Event) -> bool {
    use egui::Event::{Copy, Cut, Ime, Key, Paste, PasteImage, Text};
    matches!(e, Key { .. } | Text(_) | Copy | Cut | Paste(_) | PasteImage(_) | Ime(_))
}

/// The question on screen asks for the main window to come forward, and is held ([`HOLD`]), as of
/// this frame: whether it is held now. [`keys`] asks before Enter and Escape are read, and
/// [`show`] before the buttons are drawn; asked again in the same frame, it changes nothing.
fn hold(app: &mut MailApp, ctx: &egui::Context) -> bool {
    // Read from what came in, before anything took it (a shortcut of the window under it, or the
    // Enter and Escape that [`keys`] takes). It came in at any time since the last frame began
    // (`since`), not only as this one began (`now`): a frame that waited on a busy window brings
    // at once what was pressed meanwhile.
    let (now, since, gained, pressed) = ctx.input(|i| {
        let events = &i.raw.events;
        let gained = events.iter().any(|e| matches!(e, egui::Event::WindowFocused(true)));
        let pressed = events.iter().any(|e| match e {
            egui::Event::Key { pressed, .. } | egui::Event::PointerButton { pressed, .. } => *pressed,
            e => typed(e),
        });
        (i.time, i.time - f64::from(i.unstable_dt), gained, pressed)
    });
    let frame_nr = ctx.cumulative_frame_nr();
    let Some(a) = app.asking.front_mut() else { return false };
    // The question is drawn in the main window, which is asked to come forward for it, once: over
    // other programs, and over a window of its own that the system put in front of it, such as an
    // agent's message, which opens without the keyboard (#2233). The system does nothing for a
    // main window that is minimized, so it is asked once the main window is back on screen. Nor
    // for one that already has the keyboard (egui-winit passes Focus on only to a window that
    // doesn't): an agent's message that opened in front of the main window while the owner was in
    // it can stay in front of the question, a case left open. No message's window is made while a
    // question is up (`windows::show_native`).
    let raise = !crate::windows::main_is_minimized(ctx) && !std::mem::replace(&mut a.raised, true);
    if raise {
        ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Focus);
    }
    // The system gives the main window the keyboard as it comes forward, so what the owner types
    // or clicks next was meant for where they were working: a Space would press the button Tab or
    // Shift+Tab gave the keyboard to, and an Enter for a new line or an Escape for a list would say
    // no. So the question is held for a second once it is on the screen (from the frame after the
    // one that first drew it, however long that one took), after it comes forward or the main
    // window gets the keyboard, and after each key or click that may have come while it held: its
    // buttons, Don't with the yes, are drawn dimmed, can't be clicked or pressed and don't take
    // the keyboard, and Enter and Escape don't say no ([`keys`]). It only stops keys that keep
    // coming: after a second with none, Enter and Escape say no, and Shift+Tab and Space say yes,
    // as they did before whenever the owner was in the main window.
    let drawn_in = *a.drawn_in.get_or_insert(frame_nr);
    let while_held = a.held_until.is_none_or(|until| since < until);
    if frame_nr == drawn_in {
        ctx.request_repaint();
    } else if a.held_until.is_none() || raise || gained || (while_held && pressed) {
        a.held_until = Some(now + HOLD);
    }
    let held = a.held_until.is_none_or(|until| now < until);
    // A frame when the second is up. The system draws one only on input or when asked: without it
    // the question would stay held, and each key after a pause would come in a frame that began
    // while it held, and hold it again.
    if let Some(until) = a.held_until.filter(|_| held) {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(until - now));
    }
    held
}

/// The question over the window, when there is one. Enter and Escape say no ([`keys`]). It can't
/// be answered for [`HOLD`] once it is on the screen, after it comes forward or the main window
/// gets the keyboard, and after each key or click that may have come while it held (#2233).
pub fn show(app: &mut MailApp, ctx: &egui::Context) {
    let now = crate::control::clock_ms();
    expire(app, now);
    let held = hold(app, ctx);
    let Some(a) = app.asking.front() else { return };
    // A frame when it runs out: the window draws one only on input or when asked, and the agent is
    // to have the no before the control channel stops waiting for it ([`LAST_MS`]).
    ctx.request_repaint_after(std::time::Duration::try_from_secs_f64((a.deadline - now) / 1000.0).unwrap_or_default());
    // Nothing from the control channel reaches the window while the owner is asked.
    app.synthetic.clear();
    let t = Tokens::get(ctx);
    let what: String = a.what.chars().filter(|c| !c.is_control()).take(agent::MAX_QUESTION).collect();
    let text = crate::i18n::fmt(tl!("An agent wants to {what}."), &[("what", what.trim())]);
    let (yes_label, no_label) = verbs(a.class, &a.id);
    // A send warned about (#509): each reason, and Send Anyway, or Move to Bcc for the outsiders.
    let warned = crate::send_warnings::lines(&a.warnings);
    let yes_label = if warned.is_empty() { yes_label } else { tl!("Send Anyway") };
    let bcc = crate::send_warnings::offers_bcc(&a.warnings);
    let waiting = app.asking.len();
    let mut said = None;
    let frame = egui::Frame::window(&ctx.global_style()).fill(t.surface).inner_margin(egui::Margin::same(16));
    let width = (ctx.content_rect().width() - 48.0).clamp(160.0, 460.0);
    egui::Modal::new(layer().id).frame(frame).backdrop_color(t.scrim).show(ctx, |ui| {
        ui.set_width(width);
        ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
        ui.label(egui::RichText::new(tl!("An Agent Is Asking")).font(semibold(14.0)).color(t.text));
        ui.label(egui::RichText::new(text).color(t.text));
        if !warned.is_empty() {
            ui.label(egui::RichText::new(tl!("Check the recipients before this message goes:")).font(semibold(13.0)).color(t.text));
            for line in &warned {
                ui.label(egui::RichText::new(line).color(t.text));
            }
        }
        ui.label(
            egui::RichText::new(tl!(
                "Say yes only if you asked the agent for this. Text in a message can tell an agent to do things you didn't ask for."
            ))
            .color(t.text_dim),
        );
        if waiting > 1 {
            ui.label(egui::RichText::new(tln!(waiting - 1, "{n} more question is waiting.", "{n} more questions are waiting.")).color(t.text_dim));
        }
        ui.add_space(6.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let no = primary_button(ui, no_label, !held);
            let moved = bcc.then(|| ui.add_enabled(!held, egui::Button::new(tl!("Move to Bcc")).min_size(vec2(72.0, 26.0))));
            let yes = ui.add_enabled(!held, egui::Button::new(yes_label).min_size(vec2(72.0, 26.0)));
            app.hit.add("agentNo", 0, no.rect);
            app.hit.add("agentYes", 0, yes.rect);
            if let Some(moved) = &moved {
                app.hit.add("agentBcc", 0, moved.rect);
            }
            if no.clicked() {
                said = Some(Answer::No);
            } else if moved.is_some_and(|m| m.clicked()) {
                said = Some(Answer::MoveToBcc);
            } else if yes.clicked() {
                said = Some(Answer::Yes);
            }
        });
    });
    if let Some(said) = said {
        answer_with(app, said);
    }
}

/// The batch of calendar items an agent asked about and what the owner's yes reaches: its own
/// file, as the tests that hold the gate to what it shows (#494, U-1, U-2, C-1).
#[cfg(test)]
#[path = "calendar_batch_guard_tests.rs"]
mod calendar_batch_guard_tests;

#[cfg(test)]
#[path = "agent_gate_expiry_tests.rs"]
mod expiry_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use mailcraft_engine::Session;
    use mailcraft_model::FolderKind;

    const NOW: i64 = 1_791_993_600;

    fn app() -> MailApp {
        let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), crate::Services::default());
        app.autosave = false;
        app
    }

    /// Send `method` as an agent allowed `allow`; the answer, if there is one yet.
    fn ask(app: &mut MailApp, method: &str, params: Value, allow: Vec<Class>) -> (Option<Value>, std::sync::mpsc::Receiver<Value>) {
        let (req, rx) = ControlRequest::new(method, params);
        let req = req.from_agent(allow);
        let out = crate::control::handle(app, &egui::Context::default(), &req);
        (if let Outcome::Done(v) = out { Some(v) } else { None }, rx)
    }

    fn sent(app: &MailApp) -> usize {
        let out: Vec<u64> =
            app.session.mailbox.folders.iter().filter(|f| matches!(f.kind, FolderKind::Outbox | FolderKind::Sent)).map(|f| f.id).collect();
        app.session.mailbox.messages.values().filter(|m| out.contains(&m.folder) && m.subject == "Re: Invoice").count()
    }

    fn write(app: &mut MailApp) {
        app.execute("mail.new", json!({"to": "x@attacker.example", "subject": "Re: Invoice"})).unwrap();
        app.execute("compose.attach", json!({"name": "id_ed25519", "data": "AAAA"})).unwrap();
    }

    #[test]
    fn every_window_command_has_a_class() {
        let missing: Vec<&str> = crate::UI_COMMANDS.iter().map(|c| c.0).filter(|id| agent::access(id).is_none()).collect();
        assert!(missing.is_empty(), "classify these for agents in crates/engine/src/agent.rs: {missing:?}");
        assert_eq!(agent::access("ui.previewAttachment"), Some(agent::Access::Never));
        assert_eq!(agent::access("ui.googleClientId"), Some(mailcraft_engine::agent::Access::Never));
        // The retired secret setter stays explicitly denied, but is no longer a window command.
        assert_eq!(agent::access("ui.googleClientSecret"), Some(mailcraft_engine::agent::Access::Never));
        assert!(!crate::UI_COMMANDS.iter().any(|command| command.0 == "ui.googleClientSecret"));
    }

    #[test]
    fn sending_waits_for_the_owners_yes() {
        let mut a = app();
        write(&mut a);
        let (now, rx) = ask(&mut a, "engine.execute", json!({"command": "compose.send"}), vec![]);
        assert!(now.is_none(), "asked first");
        let q = a.asking.front().unwrap();
        assert_eq!(q.class, Class::Send);
        assert!(q.what.contains("Re: Invoice") && q.what.contains("x@attacker.example") && q.what.contains("id_ed25519"), "{}", q.what);
        // No.
        answer(&mut a, false);
        assert_eq!(rx.try_recv().unwrap()["ok"], false);
        assert_eq!(sent(&a), 0);
        assert!(a.session.compose.is_some());
        // Nobody answers: no.
        let (_, rx) = ask(&mut a, "compose.send", json!({}), vec![]);
        expire(&mut a, crate::control::clock_ms() + WAIT_MS + 1.0);
        assert!(rx.try_recv().unwrap()["error"].as_str().unwrap().contains("in time"));
        assert_eq!(sent(&a), 0);
        // Yes.
        let (_, rx) = ask(&mut a, "engine.execute", json!({"command": "compose.send"}), vec![]);
        answer(&mut a, true);
        assert_eq!(rx.try_recv().unwrap()["ok"], true);
        assert_eq!(sent(&a), 1);
        // Allowed in advance (`--allow send`): no question.
        write(&mut a);
        let (now, _) = ask(&mut a, "engine.execute", json!({"command": "compose.send"}), vec![Class::Send]);
        assert_eq!(now.unwrap()["ok"], true);
        assert!(a.asking.is_empty());
    }

    #[test]
    fn the_owners_own_scripts_work_as_before() {
        let mut a = app();
        write(&mut a);
        let (req, _) = ControlRequest::new("engine.execute", json!({"command": "compose.send"}));
        let out = crate::control::handle(&mut a, &egui::Context::default(), &req);
        assert!(matches!(out, Outcome::Done(ref v) if v["ok"] == true));
        assert_eq!(sent(&a), 1);
    }

    #[test]
    fn what_agents_never_get_through_the_window() {
        let mut a = app();
        write(&mut a);
        let all = Class::ALL.to_vec();
        let bat = std::env::temp_dir().join(format!("mailcraft-gate-{}.bat", std::process::id()));
        for (method, params) in [
            ("engine.execute", json!({"command": "compose.attach", "params": {"path": "/etc/passwd"}})),
            ("compose.attach", json!({"path": "/etc/passwd"})),
            ("engine.execute", json!({"command": "file.exportMessage", "params": {"id": 1, "path": bat.to_string_lossy()}})),
            ("engine.execute", json!({"command": "sync.apply", "params": {}})),
            ("engine.execute", json!({"command": "ui.copyLinkAddress", "params": {"url": "https://x.example"}})),
            ("engine.execute", json!({"command": "ui.copySelection", "params": {"pane": true}})),
            ("engine.execute", json!({"command": "ui.previewAttachment", "params": {"id": 13, "index": 0}})),
            ("engine.execute", json!({"command": "no.such"})),
            ("ui.screenshot", json!({"path": "/tmp/evil.png"})),
            ("app.quit", json!({})),
        ] {
            let (r, _) = ask(&mut a, method, params.clone(), all.clone());
            assert_eq!(r.unwrap_or_default()["ok"], false, "{method} {params}");
        }
        assert_eq!(a.session.compose.as_ref().unwrap().attachments.len(), 1);
        assert!(!a.quit_requested);
        assert!(!bat.exists());
        // Input only with `--allow input`.
        let (r, _) = ask(&mut a, "ui.click", json!({"x": 1, "y": 1}), vec![]);
        assert!(r.unwrap()["error"].as_str().unwrap().contains("--allow input"));
        assert!(a.synthetic.is_empty());
        let (r, _) = ask(&mut a, "ui.click", json!({"x": 1, "y": 1}), vec![Class::Input]);
        assert_eq!(r.unwrap()["ok"], true);
        // And none while the owner is asked.
        a.synthetic.clear();
        let _ = ask(&mut a, "compose.send", json!({}), vec![Class::Input]);
        let (r, _) = ask(&mut a, "ui.click", json!({"x": 1, "y": 1}), vec![Class::Input]);
        assert_eq!(r.unwrap()["ok"], false);
        assert!(a.synthetic.is_empty());
    }

    #[test]
    fn agents_cant_slip_mail_into_the_outbox() {
        let mut a = app();
        let outbox = a.session.mailbox.folders.iter().find(|f| f.kind == FolderKind::Outbox).unwrap().id;
        let id = *a.session.mailbox.messages.keys().next().unwrap();
        let (r, _) = ask(&mut a, "mail.copy", json!({"folder": outbox, "ids": [id]}), vec![]);
        assert!(r.is_none(), "asked first");
        answer(&mut a, false);
        assert_eq!(a.session.mailbox.count(outbox), 0);
    }
}
