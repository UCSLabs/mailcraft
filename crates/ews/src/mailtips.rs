// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Asking the server whether anybody has an address: the operation `GetMailTips` of [MS-OXWMT],
//! with the one tip `InvalidRecipient` ("a recipient that appears to be internal to the
//! organization but doesn't exist", as Microsoft describes it to administrators). It says so of a
//! mailbox that is hidden from the address list too, which `ResolveNames` and the Offline Address
//! Book leave out; nothing else about anybody is asked for (no automatic reply, no full mailbox).
//!
//! **It is not `RCPT TO`.** A submission server would answer the same, but unknown recipients there
//! are what an address collector causes: servers count them, signed in or not, and turn away the
//! address they come from, an office's only one perhaps. This is what a mail program asks of an
//! Exchange server as a message is addressed.
//!
//! A server that says so of anybody says nothing (it takes all mail, or doesn't know), so each
//! request asks about a made-up address ([`NOBODY`]) at each domain too, and nothing it says of a
//! domain where that one exists is taken.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::client::Client;
use crate::error::{DEFAULT_BACK_OFF_MS, Error};
use crate::http::HttpExchange;
use crate::reply::{Message, Reply};
use crate::soap::{Element, MESSAGES, TYPES};

/// The most addresses of one request: a server may answer for the first 50 alone.
pub const MAX_RECIPIENTS: usize = 50;
/// The addresses asked about in one request, which leaves room for a made-up one at the domain of
/// each.
const EACH: usize = MAX_RECIPIENTS / 2;
/// The name of the made-up address asked about at each domain.
pub const NOBODY: &str = "no-such-mailbox-5e1f7c3a9b20";

/// The request `GetMailTips` for the tip `InvalidRecipient` of some addresses.
#[derive(Clone, PartialEq, Eq)]
pub struct GetMailTips {
    sender: String,
    recipients: Vec<String>,
}

/// Counts only: who is asked about is the owner's business.
impl std::fmt::Debug for GetMailTips {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GetMailTips").field("recipients", &self.recipients.len()).finish_non_exhaustive()
    }
}

impl GetMailTips {
    /// Asks for `sender` (the account's own address) about the first [`MAX_RECIPIENTS`] of
    /// `recipients`.
    pub fn new(sender: &str, recipients: &[String]) -> Self {
        Self { sender: sender.trim().to_owned(), recipients: recipients.iter().take(MAX_RECIPIENTS).cloned().collect() }
    }

    /// The operation as the schema has it.
    pub fn element(&self) -> Element {
        let address = |name: &str, email: &str| {
            Element::new(name).child(Element::new("t:EmailAddress").text(email)).child(Element::new("t:RoutingType").text("SMTP"))
        };
        let recipients = self.recipients.iter().fold(Element::new("m:Recipients"), |all, email| all.child(address("t:Mailbox", email)));
        Element::new("m:GetMailTips")
            .child(address("m:SendingAs", &self.sender))
            .child(recipients)
            .child(Element::new("m:MailTipsRequested").text("InvalidRecipient"))
    }

    /// What the answer says of the addresses asked about. One that wasn't asked about, that it says
    /// nothing plain of, or that it didn't get to in time (`PendingMailTips`) is in neither set.
    pub fn answer(&self, reply: &Reply) -> Result<MailTips, Error> {
        let response = reply.response("GetMailTips").ok_or(Error::Unexpected)?;
        // (The answer has a class and a code of its own: `ErrorMailTipsDisabled`.)
        Message::read(response)?.ok()?;
        let all = response.child_in(MESSAGES, "ResponseMessages").ok_or(Error::Unexpected)?;
        let asked: HashSet<String> = self.recipients.iter().map(|r| r.to_lowercase()).collect();
        let mut said = MailTips::default();
        for child in all.children.iter().filter(|child| child.is(MESSAGES, "MailTipsResponseMessageType")).take(MAX_RECIPIENTS) {
            // (Refused for one address: nothing is said of that one.)
            let Ok(node) = Message::read(child).and_then(|message| message.ok()) else { continue };
            let Some(tips) = node.child_in(MESSAGES, "MailTips") else { continue };
            let text = |name: &str| tips.child_in(TYPES, name).map_or("", |n| n.text.trim());
            let email = tips.child_in(TYPES, "RecipientAddress").and_then(|r| r.child_in(TYPES, "EmailAddress")).map_or("", |n| n.text.trim());
            let email = email.to_lowercase();
            // (A list of the schema's names, with spaces between them.)
            let pending = text("PendingMailTips").split_whitespace().any(|tip| tip == "InvalidRecipient");
            if pending || !asked.contains(&email) {
                continue;
            }
            match text("InvalidRecipient") {
                "false" | "0" => said.exist.insert(email),
                "true" | "1" => said.nobodys.insert(email),
                _ => continue,
            };
        }
        Ok(said)
    }
}

/// What a server said of the addresses it was asked about, in lower case.
#[derive(Default, PartialEq, Eq)]
pub struct MailTips {
    /// Somebody has them.
    pub exist: HashSet<String>,
    /// It doesn't say that somebody has them, and has nothing more to say: nobody has, or it says
    /// that somebody has every address of their domain.
    pub nobodys: HashSet<String>,
}

/// Counts only.
impl std::fmt::Debug for MailTips {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MailTips").field("exist", &self.exist.len()).field("nobodys", &self.nobodys.len()).finish()
    }
}

/// Which of `addresses` the server says somebody has, asked for `sender`: a few requests one after
/// another, until `stop`. The first thing that goes wrong ends it, a busy server too, which isn't
/// asked again: what was said before comes with it. A server that gave no answer about one of them
/// counts as busy, once all have been asked about: it hasn't said that nobody has it.
pub async fn which_exist<E: HttpExchange>(
    client: &Client,
    exchange: &E,
    sender: &str,
    addresses: &[String],
    stop: &AtomicBool,
) -> (MailTips, Option<Error>) {
    let mut known = MailTips::default();
    let mut open = false;
    for some in addresses.chunks(EACH) {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        let mut recipients = some.to_vec();
        let mut domains: HashSet<String> = HashSet::new();
        for domain in some.iter().filter_map(|a| domain_of(a)) {
            if domains.insert(domain.clone()) {
                recipients.push(format!("{NOBODY}@{domain}"));
            }
        }
        let ask = GetMailTips::new(sender, &recipients);
        let said = match client.call(exchange, &ask.element()).await.and_then(|reply| ask.answer(&reply)) {
            Ok(said) => said,
            Err(error) => return (known, Some(error)),
        };
        for address in some.iter().map(|a| a.to_lowercase()) {
            // (That somebody has it counts once the made-up address of its domain is nobody's.)
            let made_up = domain_of(&address).map(|domain| format!("{NOBODY}@{domain}"));
            let of_everybody = made_up.as_ref().is_none_or(|made_up| said.exist.contains(made_up));
            if said.nobodys.contains(&address) || (said.exist.contains(&address) && of_everybody) {
                known.nobodys.insert(address);
            } else if said.exist.contains(&address) && made_up.is_some_and(|made_up| said.nobodys.contains(&made_up)) {
                known.exist.insert(address);
            } else {
                open = true;
            }
        }
    }
    (known, open.then_some(Error::Busy { back_off_ms: DEFAULT_BACK_OFF_MS }))
}

fn domain_of(address: &str) -> Option<String> {
    address.rsplit_once('@').map(|(_, domain)| domain.to_lowercase())
}
