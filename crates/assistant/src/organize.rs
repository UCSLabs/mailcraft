// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Putting a whole mailbox in order: a survey of who writes and how much, which the model reads
//! in place of thousands of messages, and a plan of what goes where, which the owner sees with
//! its counts and agrees to before anything moves.
//!
//! The model names searches, never messages: what each step takes is worked out here, a message
//! is taken by the first step that matches it, and flagged and pinned ones stay where they are
//! unless the step says otherwise.

use std::collections::{BTreeMap, HashSet};

use serde_json::{Value, json};

use crate::{Backend, Listener};

/// The most steps of one plan.
const MOST_STEPS: usize = 20;
/// The most senders a survey names.
const MOST_GROUPS: usize = 60;
/// The most messages one ordinary command may name: more are put in a plan.
pub(crate) const MOST_NAMED: usize = 25;

/// What a step does with the messages it takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Archive,
    Move,
    /// To Deleted Items.
    Delete,
    MarkRead,
    Categorize,
}

impl Action {
    fn parse(t: &str) -> Option<Action> {
        Some(match t {
            "archive" => Action::Archive,
            "move" => Action::Move,
            "delete" => Action::Delete,
            "markRead" => Action::MarkRead,
            "categorize" => Action::Categorize,
            _ => return None,
        })
    }

    fn command(self) -> &'static str {
        match self {
            Action::Archive => "mail.archive",
            Action::Move => "mail.move",
            Action::Delete => "mail.delete",
            Action::MarkRead => "mail.markRead",
            Action::Categorize => "mail.categorize",
        }
    }
}

/// One step of a plan, as the owner is shown it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanLine {
    pub action: Action,
    /// The folder moved to, or the category; empty for the others.
    pub to: String,
    /// The folder doesn't exist yet, and is made.
    pub new_folder: bool,
    pub count: usize,
    /// Flagged or pinned messages that match and stay.
    pub kept: usize,
    /// Who the messages are from, the most frequent first (at most three).
    pub from: Vec<String>,
    /// How many more senders there are.
    pub more: usize,
}

struct Step {
    line: PlanLine,
    ids: Vec<u64>,
    folder: Option<u64>,
    account: Option<u64>,
}

pub fn definitions() -> [Value; 2] {
    let place = json!({"type": "string", "description": "Folder: inbox, sent, archive, junk, deleted, a path as list_folders shows it such as \"Inbox/Projects\", or an id"});
    let account = json!({"type": "number", "description": "Whose folder it is, when there are several accounts: its id"});
    let query = json!({"type": "string", "description": "Search: from:, subject:, before:YYYY-MM-DD, after:YYYY-MM-DD, is:read, is:unread, has:attachment, words; empty for the whole folder"});
    [
        json!({"type": "function", "function": {
            "name": "survey_folder",
            "description": "Who fills a folder: every sender with how many messages, how many unread, the first and last date and a few subjects, and the count by year. Read this first to tidy, sort or archive a mailbox; it covers up to 10,000 messages in one call.",
            "parameters": {"type": "object", "properties": {"folder": place, "account": account, "query": query}, "required": ["folder"]}
        }}),
        json!({"type": "function", "function": {
            "name": "organize",
            "description": "Move, archive, delete (to Deleted Items), mark as read or categorize many messages at once. Give every step of the plan in one call: the owner is shown it with the number of messages of each step and says yes or no; nothing is done before. Each step takes what its search finds; a message goes to the first step that finds it. Flagged and pinned messages stay unless includeFlagged. A folder in `to` that doesn't exist is made. Answers what was done, or that the owner said no.",
            "parameters": {"type": "object", "required": ["steps"], "properties": {"steps": {"type": "array", "maxItems": MOST_STEPS, "items": {"type": "object", "required": ["folder", "action"], "properties": {
                "folder": place, "account": account, "query": query,
                "action": {"type": "string", "enum": ["archive", "move", "delete", "markRead", "categorize"]},
                "to": {"type": "string", "description": "move: the folder's name or path; categorize: the category's name"},
                "includeFlagged": {"type": "boolean"}
            }}}}}
        }}),
    ]
}

fn run(window: &mut dyn Backend, command: &str, params: Value) -> Result<Value, String> {
    window.call("engine.execute", json!({"command": command, "params": params}))
}

/// The folder's messages that `ask` (a survey or a step) is about.
fn digest(window: &mut dyn Backend, ask: &Value) -> Result<Value, String> {
    let mut params = json!({"folder": place(&ask["folder"]), "query": ask["query"].as_str().unwrap_or_default()});
    if ask["account"].is_u64() {
        params["account"] = ask["account"].clone();
    }
    run(window, "mail.digest", params)
}

/// A folder as `folder.list` framed it, or as text, or an id written as text.
fn place(v: &Value) -> Value {
    let Some(t) = v.as_str() else { return v.clone() };
    let t = t.trim();
    let t = t.strip_prefix(mailcraft_mcp::tools::UNTRUSTED_OPEN).and_then(|t| t.strip_suffix(mailcraft_mcp::tools::UNTRUSTED_CLOSE)).unwrap_or(t);
    json!(t)
}

/// `survey_folder`.
pub fn survey(window: &mut dyn Backend, args: &Value) -> Result<Value, String> {
    #[derive(Default)]
    struct Group {
        name: String,
        count: usize,
        unread: usize,
        first: String,
        last: String,
        subjects: Vec<String>,
    }
    let found = digest(window, args)?;
    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    let mut years: BTreeMap<String, usize> = BTreeMap::new();
    let (mut unread, mut kept) = (0usize, 0usize);
    for m in found["messages"].as_array().into_iter().flatten() {
        let text = |k: &str| m[k].as_str().unwrap_or_default();
        let g = groups.entry(text("email").to_string()).or_default();
        let is_unread = m["read"] == false;
        let day = text("date").get(..10).unwrap_or_default();
        g.count += 1;
        g.unread += usize::from(is_unread);
        unread += usize::from(is_unread);
        kept += usize::from(m["flagged"] == true || m["pinned"] == true);
        *years.entry(day.get(..4).unwrap_or_default().to_string()).or_default() += 1;
        if g.name.is_empty() {
            g.name = text("name").to_string();
        }
        if g.first.is_empty() || day < g.first.as_str() {
            g.first = day.to_string();
        }
        if day > g.last.as_str() {
            g.last = day.to_string();
        }
        let subject: String = text("subject").chars().take(60).collect();
        if g.subjects.len() < 2 && !subject.is_empty() && !g.subjects.contains(&subject) {
            g.subjects.push(subject);
        }
    }
    let mut list: Vec<(String, Group)> = groups.into_iter().collect();
    list.sort_by_key(|(_, g)| std::cmp::Reverse(g.count));
    let (senders, total) = (list.len(), found["total"].clone());
    let rows: Vec<Value> = list
        .into_iter()
        .take(MOST_GROUPS)
        .map(|(email, g)| json!([format!("{} <{email}>", g.name), g.count, g.unread, format!("{}..{}", g.first, g.last), g.subjects.join(" | ")]))
        .collect();
    let years: Vec<String> = years.iter().map(|(y, n)| format!("{y}: {n}")).collect();
    Ok(json!({
        "folder": found["folder"], "messages": total, "unread": unread, "flaggedOrPinned": kept, "senders": senders,
        "unsearched": found["unsearched"], "perYear": years.join(", "),
        "columns": "sender, messages, unread, dates, subjects", "bySender": rows
    }))
}

/// `organize`: work the plan out, ask the owner, carry it out.
pub fn organize(window: &mut dyn Backend, args: &Value, owner: &dyn Listener) -> Result<Value, String> {
    let asked = args["steps"].as_array().filter(|s| !s.is_empty()).ok_or("`steps` is a list with a step at least")?;
    if asked.len() > MOST_STEPS {
        return Err(format!("at most {MOST_STEPS} steps in a plan"));
    }
    let mut taken = HashSet::new();
    let mut steps = Vec::new();
    for (n, ask) in asked.iter().enumerate() {
        steps.push(work_out(window, ask, &mut taken).map_err(|e| format!("step {}: {e}. Nothing was done", n + 1))?);
    }
    steps.retain(|s| !s.ids.is_empty());
    if steps.is_empty() {
        return Ok(json!({"done": false, "why": "no message matches any step"}));
    }
    if !owner.agree(steps.iter().map(|s| s.line.clone()).collect()) {
        return Ok(json!({"done": false, "why": "the owner said no: nothing was changed"}));
    }
    let mut made: BTreeMap<(String, Option<u64>), Value> = BTreeMap::new();
    let mut done = Vec::new();
    for step in steps {
        let line = &step.line;
        let mut params = json!({"ids": step.ids});
        let result = match line.action {
            Action::Move => {
                // (Two steps may go to the same new folder.)
                let key = (line.to.to_lowercase(), step.account);
                let folder = match (step.folder, made.get(&key)) {
                    (Some(id), _) => Ok(json!(id)),
                    (None, Some(id)) => Ok(id.clone()),
                    (None, None) => {
                        let mut new = json!({"name": line.to, "parent": null});
                        if let Some(a) = step.account {
                            new["account"] = json!(a);
                        }
                        run(window, "folder.new", new).map(|r| r["id"].clone()).inspect(|id| {
                            made.insert(key, id.clone());
                        })
                    }
                };
                folder.and_then(|id| {
                    params["folder"] = id;
                    run(window, "mail.move", params)
                })
            }
            Action::Categorize => {
                params["category"] = json!(line.to);
                params["value"] = json!(true);
                run(window, line.action.command(), params)
            }
            action => run(window, action.command(), params),
        };
        done.push(match result {
            Ok(_) => json!({"command": line.action.command(), "to": line.to, "messages": line.count, "ok": true}),
            Err(e) => json!({"command": line.action.command(), "to": line.to, "messages": line.count, "ok": false, "error": e}),
        });
    }
    let failed = done.iter().any(|d| d["ok"] == false);
    Ok(json!({"done": !failed, "steps": done, "undo": "each step is one edit.undo"}))
}

/// What one step takes, and where it goes.
fn work_out(window: &mut dyn Backend, ask: &Value, taken: &mut HashSet<u64>) -> Result<Step, String> {
    let action = ask["action"].as_str().and_then(Action::parse).ok_or("`action` is archive, move, delete, markRead or categorize")?;
    let to: String = place(&ask["to"]).as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(100).collect();
    if matches!(action, Action::Move | Action::Categorize) && to.trim().is_empty() {
        return Err("`to` names where it goes".into());
    }
    let found = digest(window, ask)?;
    let account = found["account"].as_u64();
    let mut folder = None;
    if action == Action::Move {
        let mut params = json!({"folder": to, "limit": 1, "query": ""});
        if let Some(a) = account {
            params["account"] = json!(a);
        }
        folder = run(window, "mail.list", params).ok().and_then(|r| r["folder"].as_u64());
        if folder.is_none() && to.contains('/') {
            return Err(format!("there is no folder {to}: give a new folder a name without `/`"));
        }
        if folder.is_some() && folder == found["folder"].as_u64() {
            return Err("these messages are in that folder already".into());
        }
    }
    let with_flagged = ask["includeFlagged"] == true;
    let stays = matches!(action, Action::Archive | Action::Move | Action::Delete) && !with_flagged;
    let (mut ids, mut kept) = (Vec::new(), 0);
    let mut from: BTreeMap<&str, usize> = BTreeMap::new();
    for m in found["messages"].as_array().into_iter().flatten() {
        let Some(id) = m["id"].as_u64() else { continue };
        if stays && (m["flagged"] == true || m["pinned"] == true) {
            kept += 1;
        } else if !(action == Action::MarkRead && m["read"] == true) && taken.insert(id) {
            ids.push(id);
            let name = m["name"].as_str().filter(|n| !n.trim().is_empty()).or(m["email"].as_str()).unwrap_or_default();
            *from.entry(name).or_default() += 1;
        }
    }
    let mut from: Vec<(&str, usize)> = from.into_iter().collect();
    from.sort_by_key(|f| std::cmp::Reverse(f.1));
    let line = PlanLine {
        action,
        to: to.trim().to_string(),
        new_folder: action == Action::Move && folder.is_none(),
        count: ids.len(),
        kept,
        from: from.iter().take(3).map(|f| f.0.chars().filter(|c| !c.is_control()).take(40).collect()).collect(),
        more: from.len().saturating_sub(3),
    };
    Ok(Step { line, ids, folder, account })
}

/// Whether `name` with `args` would do to many messages, one by one, what a plan is for.
pub(crate) fn needs_plan(name: &str, args: &Value) -> bool {
    let named = |c: &Value| -> usize {
        let many = matches!(
            c["command"].as_str(),
            Some("mail.archive" | "mail.move" | "mail.delete" | "mail.junk" | "mail.copy" | "mail.deletePermanently")
        );
        if many { c["params"]["ids"].as_array().map_or(1, Vec::len) } else { 0 }
    };
    let count: usize = match name {
        "execute" => named(args),
        "batch" => args["commands"].as_array().into_iter().flatten().map(named).sum(),
        _ => 0,
    };
    count > MOST_NAMED
}
