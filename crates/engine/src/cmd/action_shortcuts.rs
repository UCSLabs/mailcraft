// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Action Shortcuts (#2335): several steps on the selected messages in one click
//! (Home › Action Shortcuts). A shortcut is a list of steps, each a command of
//! [`STEPS`] with its parameters; the messages it acts on are those it is run on, never named in
//! a step. Running one is one step of the history: one Undo takes back all it changed in the
//! mailbox (a reply or forward it started stays open, as one started by hand does), and a step
//! that fails leaves the mailbox as it was before the first.
//!
//! Only the commands of [`STEPS`] may be steps, with only the parameters each lists: a shortcut
//! is kept in the mailbox file, which can say anything, so what it names is checked again each
//! time it runs. A step that writes in a message (`compose.*`) comes after a Reply or Forward of
//! the same shortcut, so it only ever writes in the message that step started, never in one the
//! owner is writing. Nothing is sent by a shortcut: a reply or forward it starts stays open to
//! be sent.

use mailcraft_model::action_shortcuts::{self, ICONS, MAX_KEY, MAX_SHORTCUTS, MAX_STEPS};
use mailcraft_model::{ActionShortcut, Id, ShortcutStep, clean_name};
use serde_json::{Map, Value, json};

use super::{bad, fail, needs_message, targets_whole};
use crate::agent::{self, Access, Class};
use crate::{CmdError, CmdResult, CommandSpec, Session, p};

/// Which messages a step is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Takes {
    /// All of them, as `ids`.
    Many,
    /// One, as `id`: the one in focus when it is among them, else the first.
    One,
    /// None: it writes in the message an earlier Reply or Forward of the shortcut started.
    Written,
}

/// The commands a step may run, what messages each is given, and the parameters it may keep.
pub const STEPS: &[(&str, Takes, &[&str])] = &[
    ("mail.markRead", Takes::Many, &[]),
    ("mail.markUnread", Takes::Many, &[]),
    ("mail.flag", Takes::Many, &["due"]),
    ("mail.clearFlag", Takes::Many, &[]),
    ("mail.complete", Takes::Many, &[]),
    ("mail.categorize", Takes::Many, &["category", "value"]),
    ("mail.clearCategories", Takes::Many, &[]),
    ("mail.pin", Takes::Many, &["value"]),
    ("mail.move", Takes::Many, &["folder"]),
    ("mail.copy", Takes::Many, &["folder"]),
    ("mail.delete", Takes::Many, &[]),
    ("mail.archive", Takes::Many, &[]),
    ("mail.reply", Takes::One, &[]),
    ("mail.replyAll", Takes::One, &[]),
    ("mail.forward", Takes::Many, &[]),
    ("mail.forwardAsAttachment", Takes::Many, &[]),
    ("compose.set", Takes::Written, &["to", "cc", "bcc", "subject", "body", "importance"]),
    ("compose.highImportance", Takes::Written, &[]),
    ("compose.lowImportance", Takes::Written, &[]),
];

/// The steps that start a message to write, which a [`Takes::Written`] step writes in.
const STARTS: [&str; 4] = ["mail.reply", "mail.replyAll", "mail.forward", "mail.forwardAsAttachment"];

/// The steps a shortcut takes, for the docs of the commands that make one.
macro_rules! steps_doc {
    () => {
        r#"[{"command": string, "params"?: object}] (1 to 12, run in this order on the messages the shortcut is run on, which no step names: "mail.markRead", "mail.markUnread", "mail.flag" {"due"?}, "mail.clearFlag", "mail.complete", "mail.categorize" {"category", "value"?: bool (default true)}, "mail.clearCategories", "mail.pin" {"value"?: bool (default true)}, "mail.move" / "mail.copy" {"folder": number}, "mail.delete", "mail.archive", "mail.reply" / "mail.replyAll" (the message in focus), "mail.forward" / "mail.forwardAsAttachment", and after one of those four, writing in the message it started: "compose.set" {"to"?, "cc"?, "bcc"?, "subject"?, "body"?, "importance"?}, "compose.highImportance", "compose.lowImportance". Nothing is sent: a reply or forward stays open to be sent)"#
    };
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("quickSteps.new", "Create Action Shortcut", "Home › Action Shortcuts", new).params(NEW_DOC),
        CommandSpec::new("quickSteps.edit", "Edit Action Shortcut", "Home › Action Shortcuts", edit).params(EDIT_DOC),
        CommandSpec::new("quickSteps.remove", "Delete Action Shortcut", "Home › Action Shortcuts", remove).params(r#"{"id": number} — the shortcut, by its id (quickSteps.manage)"#),
        CommandSpec::new("quickSteps.move", "Move Action Shortcut", "Home › Action Shortcuts", move_shortcut).params(
            r#"{"id": number, "to": number} — the shortcut goes to place `to` (0: first) of the list Home › Action Shortcuts shows; a place past the end is the last"#,
        ),
        CommandSpec::new("quickSteps.manage", "Manage Action Shortcuts", "Home › Action Shortcuts", manage).reads().params(
            r#"{} — answers {"shortcuts": [{"id", "name", "icon", "key" (Ctrl+Shift+key runs it; 0: none), "steps": [{"command", "params"}]}], "icons": [string], "commands": [string] (those a step may run)}"#,
        ),
        CommandSpec::new("quickSteps.run", "Run Action Shortcut", "Home › Action Shortcuts", run)
            .params(
                r#"{"shortcut": number, "ids"?: [number]} | {"shortcut": number, "id"?: number} (default: the selected messages; for a conversation's row selected, the messages it shows) — runs the shortcut's steps in order, as one step of the history: one Undo takes back all they changed in the mailbox (a reply or forward a step started stays open to be sent or closed), and a step that fails leaves everything as it was. Answers {"shortcut", "messages", "steps": [{"command", "answer"}]}"#,
            )
            .selection(needs_message),
    ]
}

const NEW_DOC: &str = concat!(
    r#"{"name": string, "icon"?: "bolt"|"folder"|"read"|"flag"|"reply"|"forward"|"tag"|"delete"|"archive"|"check"|"star"|"pin" (default "bolt"), "key"?: 1-9 (Ctrl+Shift+key runs it; one no other shortcut has), "steps": "#,
    steps_doc!(),
    r#"} — answers the shortcut as quickSteps.manage lists it. At most 50 shortcuts"#
);

const EDIT_DOC: &str = concat!(
    r#"{"id": number, "name"?: string, "icon"?: string, "key"?: 0-9 (0 or null: none), "steps"?: "#,
    steps_doc!(),
    r#"} — what is given replaces what the shortcut had"#
);

/// The command a step may run, with what it takes; `None`: none a step may run.
fn step_kind(command: &str) -> Option<(Takes, &'static [&'static str])> {
    STEPS.iter().find(|(id, ..)| *id == command).map(|(_, takes, keys)| (*takes, *keys))
}

/// Whether `command` may be a step of a shortcut.
pub fn is_step(command: &str) -> bool {
    step_kind(command).is_some()
}

/// Why the steps can't be a shortcut's, or none: each a command of [`STEPS`] with only its own
/// parameters, a step that writes after one that starts a message, 1 to [`MAX_STEPS`] of them.
pub fn check_steps(steps: &[ShortcutStep]) -> Result<(), CmdError> {
    if steps.is_empty() {
        return Err(bad("a shortcut has at least one step"));
    }
    if steps.len() > MAX_STEPS {
        return Err(bad(format!("a shortcut has at most {MAX_STEPS} steps")));
    }
    let mut started = false;
    for (n, step) in steps.iter().enumerate() {
        let n = n.saturating_add(1);
        let Some((takes, keys)) = step_kind(&step.command) else {
            return Err(bad(format!(
                "step {n}: `{}` can't be a step of an Action Shortcut (quickSteps.manage lists those that can)",
                clip(&step.command)
            )));
        };
        if let Some(key) = step.params.keys().find(|k| !keys.contains(&k.as_str())) {
            return Err(bad(format!("step {n}: `{}` isn't a parameter `{}` takes in a shortcut", clip(key), step.command)));
        }
        if !action_shortcuts::params_fit(&step.params) {
            return Err(bad(format!("step {n}: its parameters are too long")));
        }
        if takes == Takes::Written && !started {
            return Err(bad(format!(
                "step {n}: `{}` writes in the message a Reply or Forward of the shortcut started, so it comes after one",
                step.command
            )));
        }
        started |= STARTS.contains(&step.command.as_str());
    }
    Ok(())
}

/// A name from outside, short enough to quote in an error.
fn clip(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(64).collect()
}

/// The steps given as `steps`: a list of {"command", "params"?}, each checked ([`check_steps`]).
/// Categorize and Pin set rather than toggle unless a step says otherwise.
fn read_steps(v: &Value) -> Result<Vec<ShortcutStep>, CmdError> {
    let wrong = || bad(r#"`steps` is a list of {"command": string, "params"?: object}"#);
    let list = v.get("steps").and_then(Value::as_array).ok_or_else(wrong)?;
    if list.len() > MAX_STEPS {
        return Err(bad(format!("a shortcut has at most {MAX_STEPS} steps")));
    }
    let mut steps = Vec::with_capacity(list.len());
    for item in list {
        let Value::Object(o) = item else { return Err(wrong()) };
        if let Some(k) = o.keys().find(|k| !matches!(k.as_str(), "command" | "params")) {
            return Err(bad(format!("`{}` isn't part of a step (it has `command` and `params`)", clip(k))));
        }
        let command = o.get("command").and_then(Value::as_str).ok_or_else(wrong)?.to_string();
        let mut params = match o.get("params") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => return Err(wrong()),
        };
        if matches!(command.as_str(), "mail.categorize" | "mail.pin") && !params.contains_key("value") {
            params.insert("value".into(), json!(true));
        }
        steps.push(ShortcutStep { command, params });
    }
    check_steps(&steps)?;
    Ok(steps)
}

/// The name given as `name`, cleaned; one is needed.
fn read_name(v: &Value) -> Result<String, CmdError> {
    clean_name(p::req_str(v, "name")?).ok_or_else(|| bad("a shortcut needs a name"))
}

/// The icon given as `icon`: one of [`ICONS`].
fn read_icon(v: &Value) -> Result<Option<String>, CmdError> {
    match v.get("icon") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(icon)) if ICONS.contains(&icon.as_str()) => Ok(Some(icon.clone())),
        Some(_) => Err(bad(format!("`icon` is one of {}", ICONS.join(", ")))),
    }
}

/// The key given as `key`: 1 to 9, or 0 / null for none, which no other shortcut than `except` has.
fn read_key(s: &Session, v: &Value, except: Option<u32>) -> Result<Option<u8>, CmdError> {
    let key = match v.get("key") {
        None => return Ok(None),
        Some(Value::Null) => 0,
        Some(_) => p::u64(v, "key")
            .filter(|k| *k <= u64::from(MAX_KEY))
            .and_then(|k| u8::try_from(k).ok())
            .ok_or_else(|| bad("`key` is 1 to 9 (Ctrl+Shift+1 to 9), or 0 for none"))?,
    };
    if key != 0 && s.mailbox.action_shortcuts.iter().any(|x| x.key == key && Some(x.id) != except) {
        return Err(failed!("another Action Shortcut has Ctrl+Shift+{key} already", key));
    }
    Ok(Some(key))
}

/// The shortcut `key` names: its place in the list.
fn place(s: &Session, v: &Value, key: &str) -> Result<usize, CmdError> {
    let id = p::id_strict(v, key)?.ok_or_else(|| bad(format!("`{key}` (the shortcut's id) is required")))?;
    s.mailbox.action_shortcuts.iter().position(|x| u64::from(x.id) == id).ok_or_else(|| failed!("no Action Shortcut has id {id}", id))
}

fn describe(x: &ActionShortcut) -> Value {
    json!({
        "id": x.id,
        "name": x.name,
        "icon": x.icon,
        "key": x.key,
        "steps": x.steps.iter().map(|step| json!({"command": step.command, "params": step.params})).collect::<Vec<_>>(),
    })
}

fn new(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["name", "icon", "key", "steps"])?;
    let name = read_name(v)?;
    let steps = read_steps(v)?;
    let icon = read_icon(v)?.unwrap_or_else(|| ICONS[0].to_string());
    let key = read_key(s, v, None)?.unwrap_or(0);
    if s.mailbox.action_shortcuts.len() >= MAX_SHORTCUTS {
        return Err(failed!("there are already {n} Action Shortcuts", n = MAX_SHORTCUTS));
    }
    let id = action_shortcuts::next_id(&s.mailbox.action_shortcuts);
    let made = ActionShortcut { id, name, icon, key, steps };
    let answer = describe(&made);
    s.mailbox.action_shortcuts.push(made);
    Ok(answer)
}

fn edit(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["id", "name", "icon", "key", "steps"])?;
    let i = place(s, v, "id")?;
    let id = s.mailbox.action_shortcuts.get(i).map(|x| x.id);
    let name = if v.get("name").is_some() { Some(read_name(v)?) } else { None };
    let steps = if v.get("steps").is_some() { Some(read_steps(v)?) } else { None };
    let icon = read_icon(v)?;
    let key = read_key(s, v, id)?;
    let x = s.mailbox.action_shortcuts.get_mut(i).ok_or_else(|| fail("that Action Shortcut is gone"))?;
    if let Some(name) = name {
        x.name = name;
    }
    if let Some(steps) = steps {
        x.steps = steps;
    }
    if let Some(icon) = icon {
        x.icon = icon;
    }
    if let Some(key) = key {
        x.key = key;
    }
    Ok(describe(x))
}

fn remove(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["id"])?;
    let i = place(s, v, "id")?;
    if i >= s.mailbox.action_shortcuts.len() {
        return Err(fail("that Action Shortcut is gone"));
    }
    let gone = s.mailbox.action_shortcuts.remove(i);
    Ok(json!({"id": gone.id}))
}

fn move_shortcut(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["id", "to"])?;
    let i = place(s, v, "id")?;
    let to = match v.get("to") {
        None => return Err(bad("`to` (the place it goes to; 0: first) is required")),
        Some(_) => p::u64(v, "to").ok_or_else(|| bad("`to` is a place in the list: 0 or more"))?,
    };
    if i >= s.mailbox.action_shortcuts.len() {
        return Err(fail("that Action Shortcut is gone"));
    }
    let moving = s.mailbox.action_shortcuts.remove(i);
    let to = usize::try_from(to).unwrap_or(usize::MAX).min(s.mailbox.action_shortcuts.len());
    let id = moving.id;
    s.mailbox.action_shortcuts.insert(to, moving);
    Ok(json!({"id": id, "place": to}))
}

fn manage(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &[])?;
    Ok(json!({
        "shortcuts": s.mailbox.action_shortcuts.iter().map(describe).collect::<Vec<_>>(),
        "icons": ICONS,
        "commands": STEPS.iter().map(|(id, ..)| *id).collect::<Vec<_>>(),
    }))
}

/// The shortcut that `quickSteps.run` with `params` runs, when there is one and its steps may
/// run ([`check_steps`]): for the agent's gate, which weighs each step.
pub fn shortcut_to_run<'a>(s: &'a Session, params: &Value) -> Option<&'a ActionShortcut> {
    let id = p::id_strict(params, "shortcut").ok().flatten()?;
    s.mailbox.action_shortcuts.iter().find(|x| u64::from(x.id) == id).filter(|x| check_steps(&x.steps).is_ok())
}

/// Each step of `shortcut` as it would run on the messages `params` names: its command and the
/// params it is given. For the agent's gate, which classifies each.
pub fn steps_as_run(shortcut: &ActionShortcut, params: &Value) -> Vec<(String, Value)> {
    let ids = p::ids_strict(params).ok().flatten().unwrap_or_default();
    shortcut.steps.iter().map(|step| (step.command.clone(), step_params(step, &ids, ids.first().copied()))).collect()
}

/// The params a step is run with: its own, and the messages it is given.
fn step_params(step: &ShortcutStep, here: &[Id], one: Option<Id>) -> Value {
    let mut params = step.params.clone();
    match step_kind(&step.command).map(|(takes, _)| takes) {
        Some(Takes::Many) => {
            params.insert("ids".into(), json!(here));
        }
        Some(Takes::One) => {
            if let Some(one) = one {
                params.insert("id".into(), json!(one));
            }
        }
        Some(Takes::Written) | None => {}
    }
    Value::Object(params)
}

fn run(s: &mut Session, v: &Value) -> CmdResult {
    p::only(v, &["shortcut", "id", "ids"])?;
    let i = place(s, v, "shortcut")?;
    let shortcut = s.mailbox.action_shortcuts.get(i).cloned().ok_or_else(|| fail("that Action Shortcut is gone"))?;
    // A file can say anything: what it names is checked each time it runs.
    check_steps(&shortcut.steps)?;
    let targets = targets_whole(s, v)?;
    // The steps are each a command, and each would be a step of the history of its own: they
    // are one, this command's, whose copy of the mailbox was taken before the first.
    let history = std::mem::take(&mut s.history);
    let redo = std::mem::take(&mut s.redo);
    let done = run_steps(s, &shortcut, &targets);
    s.history = history;
    s.redo = redo;
    let steps = done?;
    Ok(json!({"shortcut": shortcut.id, "name": shortcut.name, "messages": targets, "steps": steps}))
}

fn run_steps(s: &mut Session, shortcut: &ActionShortcut, targets: &[Id]) -> Result<Vec<Value>, CmdError> {
    let mut answers = Vec::with_capacity(shortcut.steps.len());
    // The message the last Reply or Forward of the shortcut started, which a step that writes
    // writes in by its id: never the one the owner is writing, which is current when the new one
    // was put behind it.
    let mut started: Option<u64> = None;
    for (n, step) in shortcut.steps.iter().enumerate() {
        let n = n.saturating_add(1);
        let takes = step_kind(&step.command).map(|(takes, _)| takes);
        // Those of the messages still here (a Delete of one in Deleted Items takes it away; a move,
        // into another account's folder too, keeps its id); the one in focus first for a step that
        // takes one.
        let here: Vec<Id> = targets.iter().copied().filter(|id| s.mailbox.message(*id).is_some()).collect();
        if here.is_empty() && takes != Some(Takes::Written) {
            return Err(failed!(
                "Step {n} of the Action Shortcut “{name}” has no message left to act on (an earlier step moved them away); nothing was changed",
                n,
                name = shortcut.name
            ));
        }
        let focus = s.sel.focus().filter(|id| here.contains(id));
        let mut params = step_params(step, &here, focus.or(here.first().copied()));
        if takes == Some(Takes::Written) {
            // (`check_steps` puts a Reply or Forward before it, and one that fails stops them all.)
            let Some(compose) = started else {
                return Err(fail("a step that writes has no message of the shortcut's Reply or Forward to write in; nothing was changed"));
            };
            if let Some(map) = params.as_object_mut() {
                map.insert("compose".into(), json!(compose));
            }
        }
        // An agent's yes was to the steps as they would run when it was asked; each is weighed
        // again as it runs now, after those before it (a message an earlier step moved into
        // Deleted Items is deleted for good by a Delete), and one that needs more than was allowed
        // stops them all.
        if let Some(allow) = s.agent.clone() {
            agent_may(s, &step.command, &params, &allow)?;
        }
        let answer = s.run(&step.command, &params).map_err(|e| {
            let why = e.in_lang(s.interface_language);
            failed!("Step {n} of the Action Shortcut “{name}” failed, and nothing was changed: {why}", n, name = shortcut.name, why)
        })?;
        if STARTS.contains(&step.command.as_str()) {
            started = answer.get("compose").and_then(Value::as_u64).or_else(|| s.compose_id());
        }
        answers.push(json!({"command": step.command, "answer": answer}));
    }
    Ok(answers)
}

/// Whether an agent allowed `allow` may run a step `command` with `params` now: refused, with
/// what it needs, when it needs a class not allowed (or one asked about every time that the
/// owner's yes didn't cover), or isn't for agents at all.
fn agent_may(s: &Session, command: &str, params: &Value, allow: &[Class]) -> Result<(), CmdError> {
    let (class, asked) = match agent::classify(s, command, params) {
        Access::Safe => return Ok(()),
        Access::Never => return Err(CmdError::Failed(format!("`{command}` isn't available to agents; nothing was changed"))),
        Access::Owner(c) => (c, false),
        Access::Asked(c) => (c, true),
    };
    let mut needs = vec![class];
    needs.extend(agent::also(s, command, params, class));
    let missing: Vec<Class> = needs.into_iter().filter(|c| !allow.contains(c)).collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(CmdError::Failed(agent::needs_owner_for(
        "quickSteps.run",
        &missing,
        asked,
        &format!("run `{command}` as a step of the shortcut, which the owner wasn't asked about; nothing was changed"),
    )))
}
