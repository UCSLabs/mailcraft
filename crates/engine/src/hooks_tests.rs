// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! When the session asks each of its hooks: the order, and what is still as it was by then.

use std::cell::{Cell, RefCell};
use std::sync::Arc;

use mailcraft_model::{FolderKind, Id, Mailbox};
use mailcraft_time::{Date, DateTime, Timestamp};
use serde_json::{Value, json};

use super::Hooks;
use crate::agent::Class;
use crate::cmd::registry;
use crate::undo::Touched;
use crate::{Clock, CmdError, CommandSpec, Registry, Session};

thread_local! {
    /// The hooks asked, in order, since [`asked`] last took them.
    static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// The hook that refuses what it is asked.
    static REFUSES: Cell<&'static str> = const { Cell::new("") };
    /// The steps done and undone ([`Session::undo_steps_moved`]) when [`asked`] last looked.
    static STEPS: Cell<u64> = const { Cell::new(0) };
}

fn note(hook: String) {
    ASKED.with_borrow_mut(|asked| asked.push(hook));
}

/// Whether the step of this command is among those to undo yet, or off them.
fn step(s: &Session) -> &'static str {
    if s.undo_steps_moved() == STEPS.get() { "" } else { ", step moved" }
}

fn refused(hook: &'static str) -> Result<(), CmdError> {
    if REFUSES.get() == hook { Err(CmdError::Failed("refused by the test".into())) } else { Ok(()) }
}

fn name(mb: &Mailbox, contact: Option<Id>) -> String {
    contact.and_then(|id| mb.contact(id)).map_or_else(|| "nobody".into(), |c| c.first.clone())
}

fn saves_first(s: &Session, id: &str, params: &Value) -> Vec<u64> {
    note(format!("saves_first {id}{}", step(s)));
    (registry::hooks().saves_first)(s, id, params)
}

fn agent_refuses(id: &str, before: &Mailbox, after: &Mailbox, allow: &[Class]) -> Result<(), CmdError> {
    note(format!("agent_refuses {id}"));
    refused("agent_refuses")?;
    (registry::hooks().agent_refuses)(id, before, after, allow)
}

fn refuses(s: &Session, before: &Mailbox) -> Result<(), CmdError> {
    note(format!("refuses{}", step(s)));
    refused("refuses")?;
    (registry::hooks().refuses)(s, before)
}

fn done(s: &mut Session) {
    note(format!("done{}", step(s)));
    (registry::hooks().done)(s);
}

fn agent_done(before: &Mailbox, after: &mut Mailbox) {
    note("agent_done".into());
    (registry::hooks().agent_done)(before, after);
}

/// (What is selected is still what was, in the mailbox that was.)
fn after_undo(s: &mut Session, now: &Mailbox, touched: &Touched) {
    note(format!("after_undo, {} selected{}", name(now, s.sel.contact), step(s)));
    (registry::hooks().after_undo)(s, now, touched);
}

fn reveal(s: &mut Session, contact: Id) {
    let selected = if s.sel.contact == Some(contact) { ", selected" } else { "" };
    note(format!("reveal {}{selected}{}", name(&s.mailbox, Some(contact)), step(s)));
    (registry::hooks().reveal)(s, contact);
}

fn recording() -> Hooks {
    Hooks { saves_first, agent_refuses, refuses, done, agent_done, after_undo, reveal }
}

/// What was asked since this was last called.
fn asked(s: &Session) -> Vec<String> {
    STEPS.set(s.undo_steps_moved());
    ASKED.with_borrow_mut(std::mem::take)
}

fn now() -> Timestamp {
    DateTime::new(Date::new(2026, 10, 14).unwrap(), 16, 0, 0).unwrap().to_timestamp(0)
}

/// Commands that come to nothing: each changes the mailbox first.
fn of_the_test() -> Vec<CommandSpec> {
    fn renamed(s: &mut Session) {
        s.mailbox.folders.iter_mut().for_each(|f| f.name.push('!'));
    }
    vec![
        CommandSpec::new("test.fails", "Fails", "Test", |s, _| {
            renamed(s);
            Err(CmdError::Failed("asked to".into()))
        }),
        CommandSpec::new("test.panics", "Panics", "Test", |s, _| {
            renamed(s);
            panic!("asked to")
        }),
        CommandSpec::new("test.inside", "Runs Another", "Test", |s, v| {
            s.run("people.new", &json!({"first": "Cleo"}))?;
            if v["fails"] == true { Err(CmdError::Failed("asked to".into())) } else { Ok(json!({})) }
        }),
    ]
}

/// A session that records what it asks, with two contacts made, Ann and then Bea, who is selected.
fn session() -> Session {
    let mut s = Session::at(Mailbox::with_local_account("Noor", "noor@example.org"), now(), 0);
    let mut specs = registry::registry().all().to_vec();
    specs.extend(of_the_test());
    s.registry = Arc::new(Registry::new(specs, recording()));
    REFUSES.set("");
    for first in ["Ann", "Bea"] {
        s.run("people.new", &json!({"first": first})).unwrap();
    }
    asked(&s);
    s
}

fn run(s: &mut Session, id: &str, params: Value) -> Vec<String> {
    s.run(id, &params).unwrap();
    asked(s)
}

/// What is asked while `id` comes to nothing, which leaves the mailbox, what is selected and the
/// steps as they were.
fn fails(s: &mut Session, id: &str, params: Value) -> Vec<String> {
    let state = |s: &Session| (s.mailbox.clone(), s.sel.contact, s.undo_label().map(str::to_string), s.redo_label().map(str::to_string));
    let before = state(s);
    assert!(s.run(id, &params).is_err(), "{id}");
    assert!(state(s) == before, "{id} changed something");
    asked(s)
}

#[test]
fn an_edit_an_undo_and_a_redo_ask_in_this_order() {
    let mut s = session();
    assert_eq!(run(&mut s, "people.new", json!({"first": "Cleo"})), ["saves_first people.new", "refuses", "done"]);
    assert_eq!(
        run(&mut s, "edit.undo", json!({})),
        ["saves_first edit.undo", "after_undo, Cleo selected, step moved", "reveal Bea, selected, step moved", "done, step moved"]
    );
    assert_eq!(
        run(&mut s, "edit.redo", json!({})),
        ["saves_first edit.redo", "after_undo, Bea selected, step moved", "reveal Cleo, selected, step moved", "done, step moved"]
    );
    // One that only reads is no step to undo, so nothing can be wrong with it as one.
    assert_eq!(run(&mut s, "folder.list", json!({})), ["saves_first folder.list", "done"]);
    // The step taken back by the program itself, outside a command.
    assert!(s.undo());
    assert_eq!(asked(&s), ["after_undo, Cleo selected, step moved", "reveal Bea, selected, step moved"]);
    // Back to where nobody was selected: nobody to show.
    for _ in 0..2 {
        s.run("edit.undo", &json!({})).unwrap();
    }
    assert_eq!(asked(&s).iter().filter(|a| a.starts_with("reveal")).count(), 1);
}

#[test]
fn an_agents_edit_and_undo_ask_in_this_order() {
    let mut s = session();
    s.agent = Some(Class::ALL.to_vec());
    assert_eq!(
        run(&mut s, "people.new", json!({"first": "Cleo", "email": "cleo@example.org"})),
        ["saves_first people.new", "agent_refuses people.new", "refuses", "done", "agent_done"]
    );
    assert_eq!(
        run(&mut s, "edit.undo", json!({})),
        [
            "saves_first edit.undo",
            "after_undo, Cleo selected, step moved",
            "reveal Bea, selected, step moved",
            "agent_refuses edit.undo",
            "done, step moved",
            "agent_done"
        ]
    );
    // Whatever the command, one that only reads too.
    assert_eq!(run(&mut s, "folder.list", json!({})), ["saves_first folder.list", "agent_refuses folder.list", "done", "agent_done"]);
}

#[test]
fn nothing_is_asked_after_a_command_that_fails() {
    for agent in [None, Some(Class::ALL.to_vec())] {
        let mut s = session();
        s.agent = agent;
        assert_eq!(fails(&mut s, "test.fails", json!({})), ["saves_first test.fails"]);
        let hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let asked = fails(&mut s, "test.panics", json!({}));
        std::panic::set_hook(hook);
        assert_eq!(asked, ["saves_first test.panics"]);
        // One that isn't there, and one there is nothing for, ask nothing at all.
        assert!(fails(&mut s, "test.missing", json!({})).is_empty());
        assert!(fails(&mut s, "edit.redo", json!({})).is_empty());
    }
}

#[test]
fn a_refusal_puts_everything_back_and_ends_the_asking() {
    let mut s = session();
    REFUSES.set("refuses");
    assert_eq!(fails(&mut s, "people.new", json!({"first": "Cleo"})), ["saves_first people.new", "refuses"]);
    s.agent = Some(Class::ALL.to_vec());
    assert_eq!(fails(&mut s, "people.new", json!({"first": "Cleo"})), ["saves_first people.new", "agent_refuses people.new", "refuses"]);
    // What an agent may do comes before what a server takes.
    REFUSES.set("agent_refuses");
    assert_eq!(fails(&mut s, "people.new", json!({"first": "Cleo"})), ["saves_first people.new", "agent_refuses people.new"]);
    // An undo has been done by then, and is taken back with its step.
    assert_eq!(
        fails(&mut s, "edit.undo", json!({})),
        ["saves_first edit.undo", "after_undo, Bea selected, step moved", "reveal Ann, selected, step moved", "agent_refuses edit.undo"]
    );
    assert!(s.can_undo() && !s.can_redo());
}

#[test]
fn a_command_inside_another_asks_for_itself_and_then_the_outer_one_does() {
    let mut s = session();
    let inner = ["saves_first test.inside", "saves_first people.new", "refuses", "done"];
    let asked = run(&mut s, "test.inside", json!({}));
    assert_eq!(asked[..4], inner);
    assert_eq!(asked[4..], ["refuses, step moved", "done, step moved"]);
    let mut s = session();
    s.run("test.inside", &json!({"fails": true})).unwrap_err();
    assert_eq!(ASKED.with_borrow_mut(std::mem::take), inner);
}

/// A message being written is saved to Drafts, a command of its own, before the one that takes the
/// window off it starts; and when it can't be saved, that one doesn't start.
#[test]
fn a_message_is_saved_before_the_command_that_leaves_it() {
    let mut s = session();
    let writes = |s: &mut Session| {
        s.run("mail.new", &json!({})).unwrap();
        s.run("compose.set", &json!({"subject": "Half a thought"})).unwrap();
        asked(s);
    };
    writes(&mut s);
    REFUSES.set("refuses");
    assert_eq!(fails(&mut s, "mail.new", json!({})), ["saves_first mail.new", "saves_first compose.saveDraft", "refuses"]);
    assert_eq!(s.compose.as_ref().unwrap().subject, "Half a thought", "it is still there to write");
    REFUSES.set("");
    assert_eq!(run(&mut s, "mail.new", json!({})), ["saves_first mail.new", "saves_first compose.saveDraft", "refuses", "done", "done, step moved"]);
    assert!(s.compose.as_ref().unwrap().subject.is_empty());
    assert!(s.mailbox.messages.values().any(|m| m.draft && m.subject == "Half a thought"));
}

/// A session with nothing above it lets an agent do nothing, and the owner everything.
#[test]
fn without_the_gate_an_agents_commands_are_all_refused() {
    let commands = Registry::new(registry::registry().all().to_vec(), Hooks::none());
    let mut s = Session::with_registry(Mailbox::with_local_account("Noor", "noor@example.org"), Clock::default(), Arc::new(commands));
    s.run("people.new", &json!({"first": "Ann"})).unwrap();
    s.agent = Some(Class::ALL.to_vec());
    for (id, params) in [("people.new", json!({"first": "Bea"})), ("edit.undo", json!({})), ("folder.list", json!({}))] {
        fails(&mut s, id, params);
    }
    s.agent = None;
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.contacts.is_empty());
}

// ---- as MailCraft runs ----

/// Some mail, as MailCraft has it, and a message of it that waits in the Outbox.
fn with_mail_to_go() -> (Session, Id, Id) {
    let mut s = Session::at(crate::sample::mailbox(now(), 0), now(), 0);
    let outbox = s.mailbox.folders.iter().find(|f| f.kind == FolderKind::Outbox).map(|f| f.id).unwrap();
    let message = s.mailbox.messages.values().find(|m| !m.draft && m.folder != outbox).map(|m| m.id).unwrap();
    s.run("mail.copy", &json!({"folder": outbox, "ids": [message]})).unwrap();
    let waiting = s.mailbox.messages.values().find(|m| m.folder == outbox).map(|m| m.id).unwrap();
    (s, outbox, waiting)
}

fn refused_for(s: &mut Session, id: &str, params: Value, class: Class) {
    let (before, steps) = (s.mailbox.clone(), s.undo_label().map(str::to_string));
    let said = s.run(id, &params).unwrap_err().to_string();
    assert!(said.contains("needs the owner") && said.contains(&format!("--allow {}", class.as_str())), "{id}: {said}");
    assert!(s.mailbox == before, "{id} changed the mailbox");
    assert_eq!(s.undo_label().map(str::to_string), steps, "{id} left a step");
    assert!(!s.can_redo(), "{id} left a step to redo");
}

#[test]
fn an_agents_mail_in_an_outbox_is_refused_and_taken_out_again() {
    let (mut s, outbox, waiting) = with_mail_to_go();
    let other = s.mailbox.messages.values().find(|m| !m.draft && m.folder != outbox && m.id != waiting).map(|m| m.id).unwrap();
    // Everything but sending: what is refused is the mail on its way, not the command.
    s.agent = Some(Class::ALL.into_iter().filter(|c| *c != Class::Send).collect());
    for id in ["mail.move", "mail.copy"] {
        refused_for(&mut s, id, json!({"folder": outbox, "ids": [other]}), Class::Send);
    }
    s.agent = Some(Class::ALL.to_vec());
    s.run("mail.copy", &json!({"folder": outbox, "ids": [other]})).unwrap();
}

/// The owner took a message out of the Outbox: an agent's Undo, which would send it after all, is
/// theirs to do.
#[test]
fn an_agents_undo_that_would_send_mail_is_refused_and_the_step_stays() {
    let (mut s, outbox, waiting) = with_mail_to_go();
    let drafts = s.mailbox.folders.iter().find(|f| f.kind == FolderKind::Drafts).map(|f| f.id).unwrap();
    s.run("mail.move", &json!({"folder": drafts, "ids": [waiting]})).unwrap();
    assert!(!s.mailbox.messages.values().any(|m| m.folder == outbox));
    s.agent = Some(Class::ALL.into_iter().filter(|c| *c != Class::Send).collect());
    refused_for(&mut s, "edit.undo", json!({}), Class::Send);
    s.agent = None;
    s.run("edit.undo", &json!({})).unwrap();
    assert!(s.mailbox.messages.values().any(|m| m.folder == outbox), "the owner's own Undo");
}

/// Each command's word for an agent is the gate's; one that no list has is not for agents.
#[test]
fn a_command_nobody_classified_is_not_for_agents() {
    use crate::agent::Access;
    let all = registry::registry();
    for spec in all.all() {
        assert_eq!(Some(spec.access), crate::agent::access(spec.id), "{}", spec.id);
    }
    let made = of_the_test();
    assert!(made.iter().all(|spec| spec.access == Access::Never));
    let said = Registry::new(made, registry::hooks()).describe(crate::keys::KeySet::OUTLOOK);
    assert!(said.as_array().unwrap().iter().all(|c| c["agent"] == "never" && c.get("needs").is_none()), "{said}");
}
