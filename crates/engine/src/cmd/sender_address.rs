// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! "It's them" (#2959): the owner's answer to a sender warning that a message carries the name
//! of someone they know on an address that isn't one of theirs
//! ([`NameReason::KnownName`](mailcraft_model::sender_warnings::NameReason::KnownName)). The
//! sender's address becomes that contact's, so that later mail from it is that person's and is
//! not warned of; an undo takes it away again, from wherever it went.
//!
//! **Where it goes.** On the contact itself, when the contact can take it: one on this computer,
//! or one whose server has room for another address (an Exchange or Microsoft 365 contact holds
//! three) in a folder that may be changed; it then goes up to the server as an edit of the contact
//! does. Otherwise (no room there, or a folder that can only be read) it is kept beside the contact
//! in MailCraft's own record of its addresses ([`mailcraft_model::KnownAlias`]), which no server
//! is sent and no download of the contact writes. Should the server refuse the change that carried
//! it up, it is kept there from then on ([`super::contacts_remote::give_up`]), not lost.
//!
//! It decides whom MailCraft trusts, so it is the owner's own word: never an agent's, asked or
//! not (`agent::NEVER`), and refused here too while an agent's command runs. It is offered only
//! where the name is all the banner warns of
//! ([`known_name_alone`](mailcraft_model::sender_warnings::known_name_alone)): never for the
//! owner's own name, nor for a message whose server says its checks failed, whose domain looks
//! like a known one, or that has any other warning or caution; nor in Junk E-mail or a folder under
//! it, which the message is moved out of first.
//!
//! **A pass, where there could be one.** Where the account's server gives a verdict on the mail it
//! takes in (Microsoft 365, a provider known to, or an IMAP server that has given one on any of
//! the account's mail), only for a message it vouches for
//! ([`Checked::Passed`](mailcraft_model::sender_warnings::Checked)). Where no verdict can ever be
//! read (an Exchange server's account, a JMAP or Zimbra one, an IMAP server that writes none, mail
//! kept on this computer alone) asking for a pass would leave no answer at all: it stays, and the
//! warning says that the sender couldn't be checked.
//!
//! An address kept beside a contact is on its card, where the owner removes it
//! (`people.removeKeptAddress`), as one on the contact itself goes by editing it: the warning is
//! then back.

use mailcraft_model::contact_sync::{ews_places, graph_places};
use mailcraft_model::sender_warnings::{Checked, address_key, known_name_alone, name_key};
use mailcraft_model::{Contact, Id, KnownAlias, Labeled, MAX_ADDRESS, Mailbox, Message};
use serde_json::{Value, json};

use super::people::{self, needs_contact};
use super::{bad, contacts_remote, fail, needs_message};
use crate::{CmdError, CmdResult, CommandSpec, Session, p};

/// The most addresses a contact is given this way: as many as an edit of the contact keeps.
const MAX_EMAILS: usize = 100;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        CommandSpec::new("people.addSenderAddress", "Add Sender's Address to Contact", "Reading Pane", add)
            .params(r#"{"id"?: number (a message; default: the one being read), "contact"?: number (the contact whose name it carries, when more than one goes by that name)} — the owner's answer to a message warned of as carrying the name of someone they know on an address that isn't one of theirs (#2959): that it is them. The sender's address becomes that contact's, so that later mail from it is not warned of; undoable. It joins the contact's addresses (and goes to its server) when the contact can take it; when its server has no room for another address (an Exchange contact holds three) or its folder can only be read, it is kept on this computer beside the contact instead, never sent anywhere, and so too when the server refuses the change. Refused when that warning isn't all the message is warned of (a failed check, a lookalike domain, a link that goes somewhere else…), for the owner's own name, for a message in Junk E-mail, and, where the account's server gives a verdict on the mail it takes in, for a message without a pass ("checked": false in its warning). Answers {"contact", "address", "kept"} (kept: true when it is kept on this computer beside the contact). Never for an agent"#)
            .selection(needs_message),
        CommandSpec::new("people.removeKeptAddress", "Remove Address Kept Beside Contact", "People", remove)
            .params(r#"{"id"?: number (a contact; default: the selected one), "address": string} — no longer count `address` as the contact's: one of those people.get gives as "keptAddresses", which people.addSenderAddress kept on this computer beside the contact (#2959). Mail from it under the contact's name is warned of again; undoable. An address on the contact itself is removed with people.edit. Answers {"contact", "address"}. Never for an agent"#)
            .selection(needs_contact),
    ]
}

/// The contact the sender of `m` would be added to: the one whose name `m` carries, or of
/// several, `contact`. Refused, with the reason, when the owner may not answer `m`'s warnings
/// with "It's them" ([`known_name_alone`]), the account's server gives verdicts and `m` has no pass
/// ([`Checked::NotPassed`]), `m` is in Junk E-mail or not in the mailbox (a message file opened
/// without being filed, which the command can't be given), the address is no usable one, or no
/// more can be kept beside contacts. A contact that can't take the address itself (its server
/// has no room, its folder can only be read) is no refusal: it is kept beside it.
pub fn contact_for(s: &mut Session, m: &Message, contact: Option<Id>) -> Result<Id, CmdError> {
    if s.mailbox.message(m.id).is_none() {
        return Err(fail("the message isn't in your mailbox: move it to a folder first"));
    }
    if s.mailbox.in_junk(m.folder) {
        return Err(fail("this message is in Junk E-mail: move it out of there first"));
    }
    match known_name_alone(&s.sender_warnings(m, true)) {
        None => return Err(fail("this message isn't warned of only for carrying the name of someone you know on another address")),
        Some(Checked::NotPassed) => return Err(fail("the sender of this message couldn't be checked")),
        Some(Checked::Passed | Checked::Unknown) => {}
    }
    // An address a contact can be given, as an edit of the contact takes one: one line, nothing
    // that could carry it out of a header or a protocol line on its way to the server, no longer
    // than an address can be, and written as an address is (`ana@@work.example` is not one).
    let address = m.from.email.trim();
    let written = address_key(address).is_some() && m.from.is_valid() && mailcraft_model::search::is_address(address);
    if !written || address.chars().count() > MAX_ADDRESS || address.chars().any(char::is_control) {
        return Err(fail("the sender has no usable e-mail address"));
    }
    let key = name_key(&m.from.name).ok_or_else(|| fail("the sender's name is nobody's in your contacts"))?;
    // As the warning found the name: a contact's name, on a contact with an address.
    let named: Vec<Id> = s
        .mailbox
        .contacts
        .values()
        .filter(|c| c.emails.iter().any(|e| address_key(&e.value).is_some()) && name_key(&c.name()).as_deref() == Some(key.as_str()))
        .map(|c| c.id)
        .collect();
    let id = match (contact, named.as_slice()) {
        (Some(id), _) if named.contains(&id) => id,
        (Some(_), _) => return Err(fail("that contact doesn't go by the sender's name")),
        (None, [one]) => *one,
        (None, []) => return Err(fail("the sender's name is nobody's in your contacts")),
        (None, _) => return Err(bad("more than one contact goes by the sender's name: name one with `contact`")),
    };
    let c = s.mailbox.contact(id).ok_or_else(|| fail("the contact is gone"))?;
    // Kept beside the contact (or marked while on its way to its server): room for it there. One on
    // this computer that takes the address itself needs none.
    let kept = &s.mailbox.known_aliases;
    let is_noted = contacts_remote::home(&s.mailbox, c.folder).is_some() || !takes(&s.mailbox, c, address);
    if is_noted && (kept.len() >= KnownAlias::MAX || kept.iter().filter(|a| a.contact == c.id).count() >= KnownAlias::MAX_PER_CONTACT) {
        return Err(fail("too many addresses are kept for your contacts on this computer"));
    }
    Ok(id)
}

/// Whether contact `c` itself can take `address`: one on this computer, or one in a folder its
/// server lets be changed whose server keeps another address. Microsoft Graph and an Exchange
/// server keep three ([`graph_places`], [`ews_places`]): another one has room only while the
/// contact has fewer, so none of those the server has is pushed out by it. Other servers keep
/// as many as the contact has; and no contact takes more than [`MAX_EMAILS`].
fn takes(mailbox: &Mailbox, c: &Contact, address: &str) -> bool {
    if c.emails.len() >= MAX_EMAILS {
        return false;
    }
    let Some(folder) = contacts_remote::home(mailbox, c.folder) else { return true };
    if !folder.writable {
        return false;
    }
    let Some(account) = mailbox.account(folder.account) else { return true };
    let placed = |emails: &[Labeled]| {
        if account.contacts_in_ews() {
            Some(ews_places(emails, &[], &[], &[]).emails.len())
        } else if account.contacts_in_graph() {
            Some(graph_places(emails, &[], &[], &[]).emails.len())
        } else {
            None
        }
    };
    let mut more = c.emails.clone();
    more.push(Labeled::new("other", address));
    match (placed(&c.emails), placed(&more)) {
        (Some(now), Some(then)) => then > now,
        _ => true,
    }
}

fn add(s: &mut Session, v: &Value) -> CmdResult {
    // (Before anything is read: an agent is refused this whatever it names.)
    if s.agent.is_some() {
        return Err(fail("only the owner says that an address is someone's, in the window"));
    }
    let id = p::message_strict(v)?.or(s.reading()).ok_or_else(|| fail("select a message first"))?;
    let contact = p::id_strict(v, "contact")?;
    let m = s.mailbox.message(id).cloned().ok_or_else(|| failed!("no message with id {id}", id))?;
    let contact = contact_for(s, &m, contact)?;
    let address = m.from.email.trim().to_string();
    let c = s.mailbox.contact(contact).ok_or_else(|| fail("the contact is gone"))?;
    if !takes(&s.mailbox, c, &address) {
        // Kept beside it, on this computer alone.
        s.mailbox.known_aliases.push(KnownAlias { contact, address: address.clone(), sent: false });
        return Ok(json!({"contact": contact, "address": address, "kept": true}));
    }
    let on_server = contacts_remote::home(&s.mailbox, c.folder).is_some();
    let server = contacts_remote::server_copy(&s.mailbox, contact);
    // The contact keeps whether an agent made it or gave it an address (#891): the owner vouched
    // for this one address, not for what an agent put there.
    s.mailbox.contact_mut(contact)?.emails.push(Labeled::new("other", address.clone()));
    contacts_remote::note_contact(&mut s.mailbox, contact, server)?;
    if on_server {
        // Marked while it is on its way: should the server refuse it, it is kept beside the
        // contact instead.
        s.mailbox.known_aliases.push(KnownAlias { contact, address: address.clone(), sent: true });
    }
    Ok(json!({"contact": contact, "address": address, "kept": false}))
}

/// Take an address kept beside a contact away from it.
fn remove(s: &mut Session, v: &Value) -> CmdResult {
    if s.agent.is_some() {
        return Err(fail("only the owner says that an address is someone's, in the window"));
    }
    let contact = people::target(s, v)?;
    let address = p::req_str(v, "address")?.trim();
    let is_it = |a: &KnownAlias| a.contact == contact && !a.sent && a.address.trim().eq_ignore_ascii_case(address);
    let at = s.mailbox.known_aliases.iter().position(is_it).ok_or_else(|| fail("that address isn't kept beside the contact"))?;
    let gone = s.mailbox.known_aliases.remove(at);
    Ok(json!({"contact": contact, "address": gone.address}))
}
