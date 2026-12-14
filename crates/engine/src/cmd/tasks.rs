// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tasks: to-do items.

use mailcraft_model::{AccountChoice, Id, Importance, Mailbox, Message, Origin, Task};
use mailcraft_time::Date;
use serde_json::{Value, json};

use super::tasks_remote::{keeps_tasks, task_accounts, tasks_home, visible_task_accounts};
use super::{bad, done, fail, needs_message};
use crate::{CmdError, CmdResult, CommandSpec, Module, Session, TaskFilter, p};

mod status;
#[cfg(test)]
mod status_tests;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("tasks.new", "New Task", "Home › New", new).key("Mod+Shift+K").params(TASK),
        CommandSpec::new("tasks.edit", "Edit Task", "Task", edit)
            .params(r#"{"id"?: number, …the fields of tasks.new but `account`: a task stays in its account}"#)
            .selection(needs_task),
        CommandSpec::new("tasks.delete", "Delete", "Home › Delete", delete).params(ONE).selection(needs_task),
        CommandSpec::new("tasks.complete", "Mark Complete", "Home › Manage Task", complete)
            .params(r#"{"value"?: bool (default: toggle), "id"?: number}"#)
            .selection(needs_task),
        CommandSpec::new("tasks.select", "Select Task", "Tasks", select).pure().params(r#"{"id": number | null} (null selects nothing; anything else that isn't an id is refused)"#),
        CommandSpec::new("tasks.get", "Get Task", "Tasks", get).pure().params(ONE),
        CommandSpec::new("tasks.statusReport", "Send Status Report", "Home › Manage Task", status::report)
            .pure()
            .params(r#"{"id"?: number (default: the selected task), "discard"?: true} — starts a new message saying how the task stands (its title, status, dates, importance, categories and notes), for the owner to address and send; nothing is sent (a message being written stays open beside it, #286; `discard` changes nothing)"#)
            .selection(needs_task),
        CommandSpec::new("tasks.arrange", "Arrange Tasks By", "View › Arrangement", arrange).pure().params(r#"{"by": "dueDate"|"categories"}"#),
        CommandSpec::new("tasks.list", "List Tasks", "Tasks", list).pure().params(
            r#"{"filter"?: "active"|"today"|"overdue"|"completed"|"all", "account"?: "all" | "here" | number} (default: what the list shows; 0 is "here"; an account without To Do is refused)"#,
        ),
        CommandSpec::new("tasks.categorize", "Categorize", "Home › Tags", categorize)
            .params(r#"{"category": string, "value"?: bool, "id"?: number}"#)
            .selection(needs_task),
        CommandSpec::new("tasks.fromMessage", "Add to Tasks", "Home › Tags", from_message)
            .params(r#"{"id"?: number, "due"?: "YYYY-MM-DD"} (a message; default: the selected one) — the task goes to the message's account when it keeps to-dos, else where a new task goes; a message with a task already shows that one. The list moves to show it"#)
            .selection(needs_message),
    ]
}

const ONE: &str = r#"{"id"?: number} (default: the selected task). An `id` that names nothing (null, text, 0, a fraction) is refused"#;
const TASK: &str = r#"{"title": string, "notes"?: string, "due"?: "YYYY-MM-DD" | null, "start"?: "YYYY-MM-DD" | null, "importance"?: "low"|"normal"|"high", "categories"?: [string], "reminder"?: "YYYY-MM-DDTHH:MM" | null, "account"?: number} — `account`: the account whose To Do keeps it, 0 for this computer (default: whose tasks the list shows; with all of them, where the last one was put; if nobody has said, it stays here and can be offered to an account later). The list moves to show it"#;

fn needs_task(s: &Session) -> Option<&'static str> {
    if s.sel.task.is_none() { Some("select a task first") } else { None }
}

fn target(s: &Session, v: &Value) -> Result<Id, CmdError> {
    let id = p::id_strict(v, "id")?.or(s.sel.task).ok_or_else(|| fail("select a task first"))?;
    s.mailbox.task(id).map(|t| t.id).ok_or_else(|| failed!("no task with id {id}", id))
}

fn apply(s: &Session, t: &mut Task, v: &Value) -> Result<(), CmdError> {
    if let Some(title) = p::str(v, "title") {
        t.title = title.replace(['\r', '\n'], " ").trim().chars().take(500).collect();
    }
    if let Some(n) = p::str(v, "notes") {
        t.notes = n.to_string();
    }
    if v.get("due").is_some() {
        t.due = p::date(v, "due")?;
    }
    if v.get("start").is_some() {
        t.start = p::date(v, "start")?;
    }
    if let Some(i) = p::str(v, "importance") {
        t.importance = Importance::parse(i).ok_or_else(|| bad("`importance` is low, normal or high"))?;
    }
    if let Some(c) = p::strings(v, "categories") {
        t.categories = c;
    }
    if v.get("reminder").is_some() {
        t.reminder = p::datetime(v, "reminder")?.map(|at| at.to_timestamp(s.offset_at(s.now())));
    }
    Ok(())
}

pub fn is_vtodo_col(c: &mailcraft_model::DavCollectionState) -> bool {
    !c.contacts && (c.components.is_empty() || c.components.iter().any(|k| k == "VTODO"))
}

pub(crate) fn dav_has_tasks(s: &Session, account: Id) -> bool {
    s.dav_enabled
        && s.mailbox.account(account).is_some_and(|a| a.may_have_dav() && a.dav.as_ref().is_some_and(|d| d.collections.iter().any(is_vtodo_col)))
}

fn dav_default_task_list(s: &Session, account: Id) -> Option<String> {
    if !s.dav_writes_on() {
        return None;
    }
    let d = s.mailbox.account(account).filter(|a| a.may_have_dav()).and_then(|a| a.dav.as_ref())?;
    d.collections
        .iter()
        .filter(|c| !c.read_only && is_vtodo_col(c))
        .find(|c| c.components.iter().any(|k| k == "VTODO"))
        .or_else(|| d.collections.iter().find(|c| !c.read_only && is_vtodo_col(c)))
        .map(|c| c.href.clone())
}

fn dav_account_for_list(s: &Session, list: &str) -> Option<Id> {
    if !s.dav_writes_on() || list.is_empty() {
        return None;
    }
    s.mailbox
        .accounts
        .iter()
        .find(|a| a.may_have_dav() && a.dav.as_ref().is_some_and(|d| d.collections.iter().any(|c| !c.read_only && is_vtodo_col(c) && c.href == list)))
        .map(|a| a.id)
}

fn dav_writable_vtodo(s: &Session, account: Id, list: &str) -> bool {
    s.dav_writes_on()
        && s.mailbox
            .account(account)
            .filter(|a| a.may_have_dav())
            .and_then(|a| a.dav.as_ref())
            .is_some_and(|d| d.collections.iter().any(|c| !c.read_only && is_vtodo_col(c) && c.href == list))
}

pub(super) fn active_task_list(s: &Session, account: AccountChoice) -> Option<&str> {
    let href = s.view.task_list.as_deref().filter(|h| !h.is_empty())?;
    if !s.dav_enabled {
        return None;
    }
    let exists = s.mailbox.accounts.iter().any(|a| {
        account.shows(&Origin { account: a.id, ..Default::default() })
            && a.may_have_dav()
            && a.dav.as_ref().is_some_and(|d| d.collections.iter().any(|c| is_vtodo_col(c) && c.href == href))
    });
    exists.then_some(href)
}

/// Whose tasks the list shows: what the owner chose, while it means something. With no account
/// that keeps tasks there is nothing to choose, and an account that no longer does is All accounts.
pub fn shown_account(s: &Session) -> AccountChoice {
    match s.view.task_account {
        AccountChoice::Account(account) if keeps_tasks(&s.mailbox, account) || dav_has_tasks(s, account) => s.view.task_account,
        AccountChoice::Here if !visible_task_accounts(&s.mailbox, s.dav_enabled).is_empty() => AccountChoice::Here,
        _ => AccountChoice::All,
    }
}

/// Where a new task goes when nothing else says: where the owner last put one, else the account
/// they sent their local tasks to. `None` when they have never said: it stays here, and the
/// question about local tasks offers it like any other.
fn last_place(s: &Session) -> Option<Id> {
    let has_dav_writable = s.dav_writes_on() && s.mailbox.accounts.iter().any(|a| dav_default_task_list(s, a.id).is_some());
    if task_accounts(&s.mailbox).is_empty() && !has_dav_writable {
        return None;
    }
    s.mailbox
        .task_place
        .filter(|place| *place == 0 || keeps_tasks(&s.mailbox, *place) || dav_default_task_list(s, *place).is_some())
        .or_else(|| tasks_home(&s.mailbox))
}

/// Where a new task goes unless told otherwise: an account, or 0 for this computer.
pub fn new_task_place(s: &Session) -> Option<Id> {
    match shown_account(s) {
        AccountChoice::Account(account) => Some(account),
        AccountChoice::Here => Some(0),
        AccountChoice::All => last_place(s),
    }
}

fn writable_task_place(s: &Session) -> Option<Id> {
    match new_task_place(s) {
        Some(account) if account != 0 && !keeps_tasks(&s.mailbox, account) && dav_default_task_list(s, account).is_none() => Some(0),
        place => place,
    }
}

/// Where `tasks.new` puts a task: where `v` says, else [`new_task_place`].
fn place_of_new(s: &Session, v: &Value) -> Result<Option<Id>, CmdError> {
    if let Some(list) = p::str(v, "list").filter(|l| !l.is_empty()) {
        if let Some(account) = v.get("account") {
            let account = account.as_u64().ok_or_else(|| bad("`account` is an account's id, or 0 for this computer"))?;
            if !dav_writable_vtodo(s, account, list) {
                return Err(fail("that task list is read-only or unavailable"));
            }
            return Ok(Some(account));
        }
        return dav_account_for_list(s, list).map(Some).ok_or_else(|| fail("that task list is read-only or unavailable"));
    }
    if let Some(account) = v.get("account") {
        let account = account.as_u64().ok_or_else(|| bad("`account` is an account's id, or 0 for this computer"))?;
        if account != 0 && !keeps_tasks(&s.mailbox, account) && dav_default_task_list(s, account).is_none() {
            return Err(bad("that account doesn't keep its to-dos with Microsoft"));
        }
        return Ok(Some(account));
    }
    if v.get("list").is_none()
        && let Some(href) = s.view.task_list.as_deref().filter(|l| !l.is_empty())
    {
        let chosen = s.view.task_list_account.or_else(|| match s.view.task_account {
            AccountChoice::Account(id) => Some(id),
            _ => None,
        });
        let account = match chosen {
            Some(id) => dav_writable_vtodo(s, id, href).then_some(id),
            None => dav_account_for_list(s, href),
        };
        if let Some(account) = account {
            return Ok(Some(account));
        }
    }
    Ok(writable_task_place(s))
}

/// Where a to-do made from a message goes: that message's account when it keeps to-dos, else
/// where a new one goes.
pub(crate) fn place_of_message(s: &Session, message: &Message) -> Option<Id> {
    if keeps_tasks(&s.mailbox, message.account) || dav_default_task_list(s, message.account).is_some() {
        Some(message.account)
    } else {
        writable_task_place(s)
    }
}

/// Where the task `id` would make with `v` goes, for the agent gate: `None` when it makes none or
/// nobody has said. The message is read as [`from_message`] reads it, so one named wrongly is an
/// error here too.
pub fn place_of(s: &Session, id: &str, v: &Value) -> Result<Option<Id>, CmdError> {
    match id {
        "tasks.new" if v.get("title").is_some_and(|title| !title.is_null()) => Ok(place_of_new(s, v).ok().flatten()),
        "tasks.fromMessage" => {
            let Some(message) = p::message_strict(v)?.or(s.reading()).and_then(|m| s.mailbox.message(m)) else { return Ok(None) };
            let made = s.mailbox.tasks.values().any(|t| t.message == Some(message.id));
            Ok(if made { None } else { place_of_message(s, message) })
        }
        _ => Ok(None),
    }
}

fn put(t: &mut Task, place: Id) {
    t.origin.account = place;
    t.kept_here = place == 0;
    // A build from before #632 doesn't know `kept_here`: it neither sends nor offers a to-do the
    // server refused, so a kept one is that too.
    t.local_only = t.kept_here;
}

/// A task just made or picked is in view: where the list doesn't show it, the list moves to it.
fn reveal(s: &mut Session, t: &Task) {
    if !shown_account(s).shows(&t.origin) {
        s.view.task_account = AccountChoice::of(&t.origin);
        s.view.task_list_account = (t.origin.account != 0).then_some(t.origin.account);
    }
    if t.origin.account == 0 || s.view.task_list.as_ref().is_some_and(|href| href != &t.list) {
        s.view.task_list = None;
        s.view.task_list_account = None;
    } else if s.view.task_list.is_some() {
        s.view.task_list_account = Some(t.origin.account);
    }
}

/// Where a task or a contact lives, as an answer says it.
pub(super) fn kept_at(mailbox: &Mailbox, origin: &Origin) -> String {
    mailbox.account(origin.account).map_or_else(|| "this computer".to_string(), |a| a.email.trim().to_string())
}

fn new(s: &mut Session, v: &Value) -> CmdResult {
    let mut t = Task::default();
    apply(s, &mut t, v)?;
    if t.title.is_empty() {
        return Err(bad("`title` is required"));
    }
    if let Some(place) = place_of_new(s, v)? {
        put(&mut t, place);
        if place != 0 {
            if let Some(list) = p::str(v, "list").filter(|l| !l.is_empty()) {
                if !dav_writable_vtodo(s, place, list) {
                    return Err(fail("that task list is read-only or unavailable"));
                }
                t.list = list.to_string();
            } else if v.get("list").is_none()
                && let Some(list) = s.view.task_list.as_deref().filter(|l| !l.is_empty() && dav_writable_vtodo(s, place, l))
            {
                t.list = list.to_string();
            } else if let Some(default_list) = dav_default_task_list(s, place) {
                t.list = default_list;
            }
        }
        // Where the owner last put one: an agent's task says nothing of where the owner's go.
        if s.agent.is_none() {
            s.mailbox.task_place = Some(place);
        }
    }
    // Its categories take the spelling of its account's list; a new name joins it.
    if p::strings(v, "categories").is_some() {
        t.categories = super::category::spelled_all(s, t.origin.account, &t.categories, &[], t.origin.account)?;
    }
    reveal(s, &t);
    let (account, kept_at) = (t.origin.account, kept_at(&s.mailbox, &t.origin));
    let id = s.mailbox.add_task(t);
    s.sel.task = Some(id);
    Ok(json!({"id": id, "account": account, "keptAt": kept_at}))
}

/// What `tasks.new` or `tasks.edit` with `v` does to a to-do's categories, read as the commands
/// read it, for the agent gate (#661): the account whose list it uses, the names given and the
/// names it had. `None` when it gives none, or the command would refuse the call.
pub(crate) fn categories_given(s: &Session, id: &str, v: &Value) -> Option<(Id, Vec<String>, Vec<String>)> {
    let given = p::strings(v, "categories")?;
    match id {
        "tasks.new" if p::str(v, "title").is_some_and(|t| !t.trim().is_empty()) => Some((place_of_new(s, v).ok()?.unwrap_or(0), given, Vec::new())),
        "tasks.edit" => {
            let t = s.mailbox.task(target(s, v).ok()?)?;
            if v.get("account").is_some_and(|account| account.as_u64() != Some(t.origin.account)) {
                return None;
            }
            Some((t.origin.account, given, t.categories.clone()))
        }
        _ => None,
    }
}

fn edit(s: &mut Session, v: &Value) -> CmdResult {
    let id = target(s, v)?;
    let mut t = s.mailbox.task(id).cloned().ok_or_else(|| fail("the task is gone"))?;
    if v.get("account").is_some_and(|account| account.as_u64() != Some(t.origin.account)) {
        return Err(bad("a task stays in its account"));
    }
    let had = t.categories.clone();
    apply(s, &mut t, v)?;
    if t.title.is_empty() {
        return Err(fail("a task needs a title"));
    }
    if p::strings(v, "categories").is_some() {
        t.categories = super::category::spelled_all(s, t.origin.account, &t.categories, &had, t.origin.account)?;
    }
    // Changed again: a change the server refused is tried again (one kept here stays so: `put`).
    t.local_only = t.kept_here;
    *s.mailbox.task_mut(id)? = t;
    Ok(json!({"id": id}))
}

fn delete(s: &mut Session, v: &Value) -> CmdResult {
    let id = target(s, v)?;
    if s.mailbox.task(id).is_some_and(|t| t.origin.is_remote() && !t.origin.id.is_empty())
        && s.mailbox.task_gone.len() >= mailcraft_model::MAX_TASK_GONE
    {
        return Err(fail("too many deletions are waiting to be sent to Microsoft To Do; wait for them to go first"));
    }
    let order = sorted(s, s.view.task_filter);
    let at = order.iter().position(|x| *x == id);
    s.mailbox.remove_task(id)?;
    if s.sel.task == Some(id) {
        s.sel.task = at.and_then(|i| order.get(i + 1).or_else(|| i.checked_sub(1).and_then(|j| order.get(j)))).copied();
    }
    Ok(json!({"deleted": id}))
}

fn complete(s: &mut Session, v: &Value) -> CmdResult {
    let id = target(s, v)?;
    let now = s.now();
    let t = s.mailbox.task_mut(id)?;
    t.local_only = t.kept_here;
    let done = p::bool(v, "value").unwrap_or(!t.is_complete());
    t.completed = if done { Some(t.completed.unwrap_or(now)) } else { None };
    let message = t.message;
    // A to-do made from a flagged message keeps that flag in step.
    if let Some(m) = message
        && let Ok(m) = s.mailbox.message_mut(m)
    {
        m.flag = if done { mailcraft_model::FlagStatus::Complete } else { mailcraft_model::FlagStatus::Flagged };
    }
    Ok(json!({"id": id, "complete": done}))
}

fn select(s: &mut Session, v: &Value) -> CmdResult {
    // `null` selects nothing, as leaving `id` out does; an id named wrongly is refused (#553).
    let named = if v.get("id").is_some_and(Value::is_null) { None } else { p::id_strict(v, "id")? };
    s.sel.task = match named {
        Some(id) => Some(s.mailbox.task(id).map(|t| t.id).ok_or_else(|| failed!("no task with id {id}", id))?),
        None => None,
    };
    done()
}

fn task_json(s: &Session, t: &Task) -> Value {
    json!({
        "id": t.id, "title": t.title, "notes": t.notes, "due": t.due.map(Date::iso), "start": t.start.map(Date::iso),
        "complete": t.is_complete(), "completed": t.completed.map(mailcraft_time::format_iso_utc), "overdue": t.is_overdue(s.today()),
        "dueLabel": t.due_label(s.today()), "importance": t.importance, "categories": t.categories, "message": t.message,
        "reminder": t.reminder.map(|r| s.local(r).iso()), "account": t.origin.account, "keptAt": kept_at(&s.mailbox, &t.origin),
    })
}

fn get(s: &mut Session, v: &Value) -> CmdResult {
    let id = target(s, v)?;
    s.mailbox.task(id).map(|t| task_json(s, t)).ok_or_else(|| fail("the task is gone"))
}

/// Tasks as the list shows them: open ones by due date (undated last), then finished ones,
/// most recently finished first.
pub fn sorted(s: &Session, filter: TaskFilter) -> Vec<Id> {
    sorted_of(s, filter, shown_account(s))
}

pub(super) fn sorted_of(s: &Session, filter: TaskFilter, account: AccountChoice) -> Vec<Id> {
    let today = s.today();
    let mut v: Vec<&Task> = s
        .mailbox
        .tasks
        .values()
        .map(|t| t.as_ref())
        .filter(|t| account.shows(&t.origin))
        .filter(|t| active_task_list(s, account).is_none_or(|href| t.list == href))
        .filter(|t| match filter {
            TaskFilter::Active => !t.is_complete(),
            TaskFilter::Today => !t.is_complete() && t.due.is_some_and(|d| d <= today),
            TaskFilter::Overdue => t.is_overdue(today),
            TaskFilter::Completed => t.is_complete(),
            TaskFilter::All => true,
        })
        .collect();
    v.sort_by(|a, b| {
        a.is_complete()
            .cmp(&b.is_complete())
            .then_with(|| b.completed.cmp(&a.completed))
            .then_with(|| a.due.is_none().cmp(&b.due.is_none()))
            .then_with(|| a.due.cmp(&b.due))
            .then_with(|| b.importance.cmp(&a.importance))
            .then(a.id.cmp(&b.id))
    });
    v.into_iter().map(|t| t.id).collect()
}

fn arrange(s: &mut Session, v: &Value) -> CmdResult {
    s.view.task_sort = crate::session::parse_enum::<crate::TaskSort>(p::req_str(v, "by")?).ok_or_else(|| bad("`by` is dueDate or categories"))?;
    Ok(json!({"by": s.view.task_sort}))
}

fn list(s: &mut Session, v: &Value) -> CmdResult {
    if active_task_list(s, shown_account(s)).is_none() {
        s.view.task_list = None;
        s.view.task_list_account = None;
    }
    let filter = match p::str(v, "filter") {
        Some(f) => crate::session::parse_enum::<TaskFilter>(f).ok_or_else(|| bad("`filter` is active, today, overdue, completed or all"))?,
        None => s.view.task_filter,
    };
    let account = match v.get("account") {
        Some(a) => AccountChoice::parse(a).ok_or_else(|| bad("`account` is all, here or an account's id"))?,
        None => shown_account(s),
    };
    // As `view.taskAccount`: an account with no to-dos of its own is refused, not listed as empty.
    if matches!(account, AccountChoice::Account(id) if !keeps_tasks(&s.mailbox, id) && !dav_has_tasks(s, id)) {
        return Err(bad("that account doesn't keep its to-dos with Microsoft"));
    }
    let items: Vec<Value> = sorted_of(s, filter, account).into_iter().filter_map(|id| s.mailbox.task(id)).map(|t| task_json(s, t)).collect();
    Ok(json!({"filter": filter, "account": account.code(), "tasks": items}))
}

/// What a Categorize call does, as its params say: the to-do, the category, the account whose
/// list the to-do uses, and whether it is put on. The agent gate reads them through this too
/// (#661), so that the two never differ.
pub(crate) fn categorizing(s: &Session, v: &Value) -> Result<(Id, String, Id, bool), CmdError> {
    let id = target(s, v)?;
    let name = mailcraft_model::remote::category_name(p::req_str(v, "category")?).ok_or_else(|| bad("`category` is empty"))?;
    let t = s.mailbox.task(id).ok_or_else(|| failed!("no task with id {id}", id))?;
    let (account, has) = (t.origin.account, t.categories.iter().any(|x| mailcraft_model::sync::same_category(x, &name)));
    Ok((id, name, account, p::bool(v, "value").unwrap_or(!has)))
}

fn categorize(s: &mut Session, v: &Value) -> CmdResult {
    let (id, name, account, on) = categorizing(s, v)?;
    // The to-do takes the spelling of its account's list; a new name joins that list.
    let spelling = super::category::spelled(s, account, &name, on)?;
    if on && let Some(t) = s.mailbox.task(id).filter(|t| super::category::has_own_spelling(&t.categories, &name)) {
        return Ok(json!({"id": id, "categories": t.categories}));
    }
    let t = s.mailbox.task_mut(id)?;
    t.categories.retain(|x| !mailcraft_model::sync::same_category(x, &name));
    if on {
        t.categories.push(spelling);
    }
    Ok(json!({"id": id, "categories": t.categories}))
}

fn from_message(s: &mut Session, v: &Value) -> CmdResult {
    let mid = p::message_strict(v)?.or(s.reading()).ok_or_else(|| fail("select a message first"))?;
    let due = p::date(v, "due")?;
    let m = s.mailbox.message(mid).ok_or_else(|| failed!("no message with id {id}", id = mid))?;
    // One to-do per message.
    if let Some(existing) = s.mailbox.tasks.values().find(|t| t.message == Some(mid)).cloned() {
        s.sel.task = Some(existing.id);
        reveal(s, &existing);
        return Ok(json!({"id": existing.id, "existing": true}));
    }
    let place = place_of_message(s, m);
    let mut task = Task {
        title: m.topic(),
        notes: format!("From {}: {}", m.from.display(), crate::list::shown_preview(s, m, 300)),
        due,
        message: Some(mid),
        importance: m.importance,
        ..Default::default()
    };
    if let Some(place) = place {
        put(&mut task, place);
        if place != 0 {
            if let Some(list) = s.view.task_list.as_deref().filter(|l| !l.is_empty() && dav_writable_vtodo(s, place, l)) {
                task.list = list.to_string();
            } else if let Some(default_list) = dav_default_task_list(s, place) {
                task.list = default_list;
            }
        }
    }
    reveal(s, &task);
    let id = s.mailbox.add_task(task);
    let m = s.mailbox.message_mut(mid)?;
    if m.flag == mailcraft_model::FlagStatus::None {
        m.flag = mailcraft_model::FlagStatus::Flagged;
    }
    s.sel.task = Some(id);
    s.view.module = Module::Tasks;
    Ok(json!({"id": id, "existing": false}))
}
