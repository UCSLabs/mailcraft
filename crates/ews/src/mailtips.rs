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
use crate::error::Error;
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

    /// Those of the addresses asked about that the answer says somebody has, in lower case. One it
    /// says nobody has, says nothing of, or didn't get to in time (`PendingMailTips`) isn't one,
    /// nor is one that wasn't asked about.
    pub fn answer(&self, reply: &Reply) -> Result<HashSet<String>, Error> {
        let response = reply.response("GetMailTips").ok_or(Error::Unexpected)?;
        // (The answer has a class and a code of its own: `ErrorMailTipsDisabled`.)
        Message::read(response)?.ok()?;
        let all = response.child_in(MESSAGES, "ResponseMessages").ok_or(Error::Unexpected)?;
        let asked: HashSet<String> = self.recipients.iter().map(|r| r.to_lowercase()).collect();
        let mut exist = HashSet::new();
        for child in all.children.iter().filter(|child| child.is(MESSAGES, "MailTipsResponseMessageType")).take(MAX_RECIPIENTS) {
            // (Refused for one address: nothing is said of that one.)
            let Ok(node) = Message::read(child).and_then(|message| message.ok()) else { continue };
            let Some(tips) = node.child_in(MESSAGES, "MailTips") else { continue };
            let text = |name: &str| tips.child_in(TYPES, name).map_or("", |n| n.text.trim());
            let email = tips.child_in(TYPES, "RecipientAddress").and_then(|r| r.child_in(TYPES, "EmailAddress")).map_or("", |n| n.text.trim());
            let email = email.to_lowercase();
            // (A list of the schema's names, with spaces between them.)
            let pending = text("PendingMailTips").split_whitespace().any(|tip| tip == "InvalidRecipient");
            if !pending && matches!(text("InvalidRecipient"), "false" | "0") && asked.contains(&email) {
                exist.insert(email);
            }
        }
        Ok(exist)
    }
}

/// Which of `addresses` the server says somebody has, in lower case, asked for `sender`: a few
/// requests one after another, until `stop`. The first thing that goes wrong ends it, a busy server
/// too, which isn't asked again: what was said before comes with it.
pub async fn which_exist<E: HttpExchange>(
    client: &Client,
    exchange: &E,
    sender: &str,
    addresses: &[String],
    stop: &AtomicBool,
) -> (HashSet<String>, Option<Error>) {
    let mut exist = HashSet::new();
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
            Err(error) => return (exist, Some(error)),
        };
        let says_nothing = |address: &str| domain_of(address).is_none_or(|domain| said.contains(&format!("{NOBODY}@{domain}")));
        exist.extend(some.iter().map(|a| a.to_lowercase()).filter(|a| said.contains(a) && !says_nothing(a)));
    }
    (exist, None)
}

fn domain_of(address: &str) -> Option<String> {
    address.rsplit_once('@').map(|(_, domain)| domain.to_lowercase())
}
