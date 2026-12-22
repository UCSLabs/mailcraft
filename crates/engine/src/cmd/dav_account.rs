// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An account's calendar and contacts servers (CalDAV and CardDAV, #209, spec C4): the settings
//! ([`DavServer`], `Account::dav`) and the commands that set and clear them, and the host's side of
//! a synchronisation ([`super::dav_sync`]).
//!
//! The engine asks nothing of any server. `account.davSet` checks the settings as text, as
//! `account.edit` does an Exchange server's, and keeps them; nothing is sent until a host with
//! sockets is asked to look, which it does only for what these settings name. The password is
//! never a setting: the window holds it, per origin ([`DavServer::origins`]), and never lends one
//! origin's to another.
//!
//! A preview ([`Session::dav_enabled`]): on in the desktop app unless it is started with
//! `MAILCRAFT_DAV=0`, off everywhere else. Calendars are
//! only read unless it is started with `MAILCRAFT_DAV=1` ([`Session::dav_writes_on`]).

use mailcraft_model::{Account, AccountKind, DavServer, origin_of};
use serde_json::{Value, json};

use super::{bad, fail};
use crate::{CmdError, CmdResult, CommandSpec, Session, p};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("account.davAdd", "Add Calendar and Contacts Account", "File › Info", add)
            .params(r#"{"name"?: string, "calendarHomes"?: [string] (the https:// addresses of its CalDAV homes, at most 8), "contactHomes"?: [string] (its CardDAV homes), "username"?: string (the name that signs in), "trusted"?: string (the SHA-256 fingerprint of the one certificate trusted for these servers besides the system's)} — adds a standalone CalDAV / CardDAV account with no mail folders or mail server. Checked as text only: https, no user name in an address, not Microsoft's or Google's; nothing is sent. Answers {"id", "origins": number}"#)
            .when(switched_on),
        CommandSpec::new("account.davSet", "Calendar and Contacts Server", "File › Info", set)
            .params(r#"{"id": number (an account), "name"?: string (for a standalone DAV account), "calendarHomes"?: [string] (the https:// addresses of its CalDAV homes, at most 8), "contactHomes"?: [string] (its CardDAV homes), "username"?: string (the name that signs in; empty: the account's address), "trusted"?: string (the SHA-256 fingerprint of the one certificate trusted for these servers besides the system's), "separatePassword"?: bool (the password for them is not the account's own)} — keeps where the account's calendars and contacts are. Checked as text only: https, no user name in an address, not Microsoft's or Google's; nothing is sent. The password is never a setting: it is held per origin, and never borrowed from another. Another user name or certificate, or a home taken away, is another server: what was read from the old one is forgotten (of a home taken away, only what was in it). Can't be undone, and nothing before it can. Answers {"id", "origins": number, "changedServer": bool, "lost": [title] (events whose change still waited for what is forgotten), "messages": [string] (what became of contact changes the server had not been told of)}"#)
            .when(switched_on),
        CommandSpec::new("account.davOff", "Stop Using Calendar and Contacts Server", "File › Info", off)
            .params(r#"{"id": number (an account)} — forgets where the account's calendars and contacts server is and what was kept of its collections; nothing is sent and nothing is removed from the server. Can't be undone, and nothing before it can. Answers {"id", "off": bool (the account had one), "lost": [title] (events whose change still waited for it), "messages": [string] (what became of contact changes the server had not been told of)}"#),
    ]
}

/// Why the feature is out of reach, when it is: the host didn't switch it on.
pub(super) fn switched_on(s: &Session) -> Option<&'static str> {
    if s.dav_enabled { None } else { Some("isn't switched on yet") }
}

/// Whether an account may have calendar and contacts servers of its own
/// ([`Account::may_have_dav`]). The window asks the same before it offers them.
pub fn may_have(a: &Account) -> bool {
    a.may_have_dav()
}

/// The list of addresses a command's `key` holds, over `before`, or an error naming it.
fn homes(v: &Value, key: &str, before: &[String]) -> Result<Vec<String>, CmdError> {
    match v.get(key) {
        None => Ok(before.to_vec()),
        Some(Value::Array(list)) => {
            if list.len() > DavServer::MAX_HOMES {
                return Err(bad(format!("`{key}` has at most {} addresses", DavServer::MAX_HOMES)));
            }
            let mut homes: Vec<String> = Vec::new();
            for entry in list {
                let Value::String(address) = entry else { return Err(bad(format!("`{key}` is a list of strings"))) };
                let address = address.trim().to_string();
                if !homes.contains(&address) {
                    homes.push(address);
                }
            }
            Ok(homes)
        }
        Some(_) => Err(bad(format!("`{key}` is a list of strings"))),
    }
}

fn read_server_strings(v: &Value, server: &mut DavServer) -> Result<(), CmdError> {
    for (key, field) in [("username", &mut server.username), ("trusted", &mut server.trusted)] {
        match v.get(key) {
            None => {}
            Some(Value::String(text)) => *field = text.trim().to_string(),
            Some(_) => return Err(bad(format!("`{key}` is a string"))),
        }
    }
    Ok(())
}

fn check_server(server: &DavServer) -> Result<(), CmdError> {
    if let Some((setting, why)) = server.problem() {
        let name = match setting {
            "homes" => "`calendarHomes` and `contactHomes`",
            "username" => "`username`",
            _ => "`trusted`",
        };
        return Err(bad(format!("{name} {why}")));
    }
    Ok(())
}

fn clean_name(text: &str) -> String {
    text.replace(char::is_control, " ").trim().chars().take(254).collect()
}

pub(super) fn default_dav_name(server: &DavServer) -> String {
    let raw = if !server.username.is_empty() {
        server.username.clone()
    } else if let Some(origin) = server.calendar_homes.iter().chain(&server.contact_homes).find_map(|h| origin_of(h)) {
        origin.strip_prefix("https://").or_else(|| origin.strip_prefix("http://")).unwrap_or(&origin).to_string()
    } else {
        "CalDAV / CardDAV".to_string()
    };
    clean_name(&raw)
}

fn add(s: &mut Session, v: &Value) -> CmdResult {
    if s.mailbox.accounts.len() >= super::account::MAX_ACCOUNTS {
        return Err(fail("there are too many accounts"));
    }
    let mut name = match v.get("name") {
        None => String::new(),
        Some(Value::String(text)) => clean_name(text),
        Some(_) => return Err(bad("`name` is a string")),
    };
    let mut server = DavServer { separate_password: true, ..Default::default() };
    server.calendar_homes = homes(v, "calendarHomes", &[])?;
    server.contact_homes = homes(v, "contactHomes", &[])?;
    read_server_strings(v, &mut server)?;
    if server.username.is_empty() {
        return Err(bad("`username` is required"));
    }
    if server.calendar_homes.is_empty() && server.contact_homes.is_empty() {
        return Err(bad("`calendarHomes` and `contactHomes` need a calendar or contacts address"));
    }
    check_server(&server)?;
    if name.is_empty() {
        name = default_dav_name(&server);
    }
    let origins = server.origins().len();
    let id = s.mailbox.add_account(Account { kind: AccountKind::Dav, name, email: String::new(), dav: Some(server), ..Default::default() });
    s.dirty = true;
    Ok(json!({"id": id, "origins": origins}))
}

fn set(s: &mut Session, v: &Value) -> CmdResult {
    let id = p::req_id(v, "id")?;
    let account = s.mailbox.account(id).ok_or_else(|| failed!("no account with id {id}", id))?;
    if !may_have(account) {
        return Err(fail(
            "this account has no calendar and contacts server of its own: a Microsoft account keeps its calendars through Microsoft, and a shared mailbox follows its owner's",
        ));
    }
    let new_name = match v.get("name") {
        None => None,
        Some(Value::String(text)) => Some(clean_name(text)),
        Some(_) => return Err(bad("`name` is a string")),
    };
    let is_dav = account.kind == AccountKind::Dav;
    let before = account.dav.clone();
    let mut server = before.clone().unwrap_or_default();
    server.calendar_homes = homes(v, "calendarHomes", &server.calendar_homes)?;
    server.contact_homes = homes(v, "contactHomes", &server.contact_homes)?;
    read_server_strings(v, &mut server)?;
    if is_dav && server.username.is_empty() {
        return Err(bad("`username` is required"));
    }
    match v.get("separatePassword") {
        None => {}
        Some(Value::Bool(separate)) => server.separate_password = *separate,
        Some(_) => return Err(bad("`separatePassword` is true or false")),
    }
    // (An Exchange server account's mail password never goes to these servers: they always have
    // their own, whatever was asked, #1971; nor does a token, a JMAP account's bearer one, #1014,
    // or an OAuth sign-in's, #2408.)
    if account.mail_secret_never_to_dav() {
        server.separate_password = true;
    }
    check_server(&server)?;
    // Another server is another place: what the old one said of its collections is not the new
    // one's. (A change of the password flag alone is no other server.)
    let changed = before.as_ref().is_some_and(|was| was.is_another_server(&server));
    let mut old_collections = before.as_ref().map(|was| was.left_by(&server)).unwrap_or_default();
    if let Some(was) = &before {
        let books = super::dav_contacts::books_here(&s.mailbox, id);
        old_collections.extend(books.into_iter().filter(|href| was.leaves(&server, href, true)));
        let calendars = super::dav_sync::calendars_here(&s.mailbox, id);
        old_collections.extend(calendars.into_iter().filter(|href| was.leaves(&server, href, false)));
    }
    server.collections.retain(|c| !old_collections.contains(&c.href));
    let origins = server.origins().len();
    let unsent = super::dav_contacts::unsent(&s.mailbox, id, &old_collections);
    let fallback_name = default_dav_name(&server);
    let acct = s.mailbox.account_mut(id)?;
    acct.dav = Some(server);
    if is_dav && let Some(name) = new_name {
        acct.name = if name.is_empty() { fallback_name } else { name };
    }
    let lost = if changed { super::dav_sync::forget_account(s, id, &old_collections) } else { Vec::new() };
    s.dirty = true;
    let messages = super::dav_contacts::unsent_lines(&s.mailbox, &unsent);
    Ok(json!({"id": id, "origins": origins, "changedServer": changed, "lost": lost, "messages": messages}))
}

fn off(s: &mut Session, v: &Value) -> CmdResult {
    let id = p::req_id(v, "id")?;
    let books = super::dav_contacts::books_here(&s.mailbox, id);
    let calendars = super::dav_sync::calendars_here(&s.mailbox, id);
    let account = s.mailbox.account_mut(id).map_err(|_| failed!("no account with id {id}", id))?;
    let is_dav = account.kind == AccountKind::Dav;
    let old = account.dav.take();
    let had = old.is_some();
    let mut lost = Vec::new();
    let mut messages = Vec::new();
    if old.is_some() || (is_dav && (!books.is_empty() || !calendars.is_empty())) {
        let mut collections: Vec<String> = old.into_iter().flat_map(|o| o.collections.into_iter().map(|c| c.href)).collect();
        collections.extend(books);
        collections.extend(calendars);
        let unsent = super::dav_contacts::unsent(&s.mailbox, id, &collections);
        lost = super::dav_sync::forget_account(s, id, &collections);
        messages = super::dav_contacts::unsent_lines(&s.mailbox, &unsent);
        s.dirty = true;
    }
    if is_dav {
        s.mailbox.remove_account(id)?;
        if s.mailbox.accounts.iter().all(|a| a.kind == AccountKind::Dav) {
            s.mailbox.add_account(Account::default());
        }
        s.mailbox_changed();
        s.dirty = true;
    }
    Ok(json!({"id": id, "off": had || is_dav, "lost": lost, "messages": messages}))
}
