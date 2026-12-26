// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The other servers an account's owner names as receiving its mail, a mail filter say, whose
//! verdict on a sender is then believed (#2198). The model is `mailcraft_model::trusted_servers`.

use mailcraft_model::{Account, MAX_TRUSTED_SERVERS, TrustedServerProblem, clean_trusted_servers};
use serde_json::{Value, json};

use super::bad;
use crate::{CmdError, CmdResult, CommandSpec, Session, p};

/// Longest an entry of the params may be: a longer one is refused.
const MAX_FIELD: usize = 1_000;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("account.trustedServers", "Trusted Servers", "File › Account Settings", list)
            .pure()
            .params(r#"{"id": number} — the other servers named for the account: {"id", "email", "servers": [string], "takes": bool (whether it takes any: an IMAP account not at Microsoft's)}"#),
        CommandSpec::new("account.setTrustedServers", "Set Trusted Servers", "File › Account Settings", set).params(
            r#"{"id": number, "servers": [string]} — the authserv-ids (the name before the first ";" of an Authentication-Results header) of other servers that receive all of the account's mail, such as a mail filter in front of its server, in place of those it had (an empty list clears it); at most 5 host names, matched exactly. Their Authentication-Results are then believed where they are the topmost on a message, written under exactly that name, with that server's own Received line (by <name>) below them and above them only one Received line by the account's IMAP server or a host of its domain, and hops to the mailbox store above that; mail already downloaded may stay unconfirmed until it is downloaded again. Never the name the account's own server uses, nor a server whose Received line carries a name of that server's domain; a name that leaves new mail unconfirmed is best taken out. What they say of DMARC decides whether the sender is confirmed, so only a server that receives all the account's mail belongs here, as a sender who gets past it can write the same headers. Answers as account.trustedServers"#,
        ),
    ]
}

fn account_of(s: &Session, v: &Value) -> Result<Account, CmdError> {
    let id = p::req_id(v, "id")?;
    s.mailbox.account(id).cloned().ok_or_else(|| failed!("no account with id {id}", id))
}

fn shown(a: &Account) -> Value {
    json!({"id": a.id, "email": a.email, "servers": a.trusted_servers, "takes": a.takes_trusted_servers()})
}

fn list(s: &mut Session, v: &Value) -> CmdResult {
    Ok(shown(&account_of(s, v)?))
}

fn too_many() -> CmdError {
    failed!("an account names {max} servers at most", max = MAX_TRUSTED_SERVERS)
}

/// The list the params give, as `account.setTrustedServers` keeps it; why it can't be kept else.
pub(crate) fn given(v: &Value) -> Result<Vec<String>, CmdError> {
    let Some(Value::Array(given)) = v.get("servers") else { return Err(bad("`servers` (a list) is required")) };
    if given.len() > MAX_TRUSTED_SERVERS.saturating_mul(4) {
        return Err(too_many());
    }
    let typed = given
        .iter()
        .map(|x| {
            let entry = x.as_str().ok_or_else(|| bad("each of `servers` is a string"))?;
            if entry.chars().nth(MAX_FIELD).is_some() {
                return Err(bad("an entry of `servers` is too long"));
            }
            Ok(entry.to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    clean_trusted_servers(&typed).map_err(|problem| match problem {
        TrustedServerProblem::NotAName(name) => failed!("\"{name}\" isn't a server's name", name),
        TrustedServerProblem::TooMany => too_many(),
    })
}

fn set(s: &mut Session, v: &Value) -> CmdResult {
    let a = account_of(s, v)?;
    let kept = given(v)?;
    // Any may be left with none.
    if !kept.is_empty() && !a.takes_trusted_servers() {
        return Err(failed!("only an IMAP account whose incoming server isn't at Microsoft names servers"));
    }
    let account = s.mailbox.account_mut(a.id)?;
    account.trusted_servers = kept;
    Ok(shown(account))
}
