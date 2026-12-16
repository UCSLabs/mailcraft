// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Routing of public folder requests (#1263), after Microsoft's "Route public folder hierarchy
//! requests" and "Route public folder content requests".
//!
//! A request about the public folder tree names the hierarchy mailbox in two header fields, a
//! request about a folder's items the mailbox that holds them. Where they are comes from
//! Autodiscover, asked at the host of the account's Exchange Web Services address and nowhere
//! else, as for the address book ([`crate::oab`]): the sign-in goes to the account's server alone.
//! `GetUserSettings` says the hierarchy's two values; the folder's `PR_REPLICA_LIST` names the
//! content mailbox, whose address a second Autodiscover request gives. Nothing of it is kept
//! after the run. A server that doesn't say any of this is asked without the fields.

use std::sync::atomic::Ordering;

use mailcraft_model::sync::EwsDirectoryRequest;

use crate::error::Error;
use crate::folder::FolderId;
use crate::http::{HttpExchange, HttpRequest, Method, Secret};
use crate::reply::{Reply, retry_after_ms};
use crate::run::{Asked, BUSY_TRIES, Run, Stop};
use crate::soap::{Element, MESSAGES, SOAP, TYPES};
use crate::xml::{self, Node};

/// The namespace of the SOAP Autodiscover service.
const AUTODISCOVER: &str = "http://schemas.microsoft.com/exchange/2010/Autodiscover";
const ADDRESSING: &str = "http://www.w3.org/2005/08/addressing";
/// The largest Autodiscover answer read.
const MAX_ANSWER: usize = 256 * 1024;
/// The longest header value taken from a server.
const MAX_VALUE: usize = 320;
/// The most milliseconds one run waits for route discovery, every lookup together: the routing is
/// optional, so its `Retry-After` waits share this budget; short retries fit, a long one doesn't
/// (#1365 review).
const ROUTE_RETRY_BUDGET_MS: u32 = 60_000;

/// The two values that name the public folder mailbox a request is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Route {
    anchor: String,
    mailbox: String,
}

impl Route {
    pub(crate) fn on(&self, request: HttpRequest) -> HttpRequest {
        request.field_added("X-AnchorMailbox", &self.anchor).field_added("X-PublicFolderMailbox", &self.mailbox)
    }
}

/// A server's word as a header field may carry it: something like an address, and nothing else.
pub(crate) fn header_value(text: &str) -> Option<String> {
    let text = text.trim();
    // (Everything an SMTP address may hold (RFC 5321 `atext` and the `@`): Exchange allows e.g.
    // `!` in a public-folder mailbox alias, and a header refused here would send the run's
    // requests unrouted after all (#1270 review).)
    let plain = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-/=?^_`{|}~.@".contains(c);
    (!text.is_empty() && text.len() <= MAX_VALUE && text.contains('@') && text.chars().all(plain)).then(|| text.to_owned())
}

fn settings_request(ews_url: &str, email: &str, authorization: &Secret) -> Result<HttpRequest, Error> {
    let url = format!("{}/autodiscover/autodiscover.svc", crate::oab::origin(ews_url).ok_or(Error::Unexpected)?);
    let setting = |name: &str| format!("<a:Setting>{name}</a:Setting>");
    let body = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"{SOAP}\" xmlns:a=\"{AUTODISCOVER}\" xmlns:w=\"{ADDRESSING}\">\
         <s:Header><a:RequestedServerVersion>Exchange2013</a:RequestedServerVersion>\
         <w:Action>{AUTODISCOVER}/Autodiscover/GetUserSettings</w:Action><w:To>{}</w:To></s:Header>\
         <s:Body><a:GetUserSettingsRequestMessage><a:Request><a:Users><a:User><a:Mailbox>{}</a:Mailbox></a:User></a:Users>\
         <a:RequestedSettings>{}{}</a:RequestedSettings></a:Request></a:GetUserSettingsRequestMessage></s:Body></s:Envelope>",
        xml::escape_text(&url),
        xml::escape_text(email),
        setting("PublicFolderInformation"),
        setting("InternalRpcClientServer"),
    );
    let fields = [("Authorization", authorization.expose()), ("Content-Type", "text/xml; charset=utf-8"), ("Accept", "text/xml")];
    // (Optional: a server without the routing service, or one that won't sign this request in,
    // says nothing about the EWS sign-in of the run itself (#1270 review).)
    Ok(HttpRequest::new(Method::Post, &url, &fields, body.into_bytes())?.with_response_limit(MAX_ANSWER).optional())
}

/// The value of the user setting `name`, wherever in `node` it stands.
fn setting<'a>(node: &'a Node, name: &str) -> Option<&'a str> {
    if node.name == "UserSetting" && node.text_of("Name") == name {
        return Some(node.text_of("Value"));
    }
    node.children.iter().find_map(|child| setting(child, name))
}

/// The hierarchy's route from a `GetUserSettings` answer.
pub(crate) fn hierarchy_of(body: &[u8]) -> Option<Route> {
    let root = xml::parse(body).ok()?;
    let anchor = header_value(setting(&root, "PublicFolderInformation")?)?;
    let mailbox = header_value(setting(&root, "InternalRpcClientServer")?)?;
    Some(Route { anchor, mailbox })
}

/// `GetFolder` of `folders`, asking for the list of mailboxes that hold their items.
fn replicas_of(folders: &[FolderId]) -> Element {
    let property = Element::new("t:ExtendedFieldURI").attr("PropertyTag", "0x6698").attr("PropertyType", "Binary");
    let shape =
        Element::new("m:FolderShape").child(Element::new("t:BaseShape").text("IdOnly")).child(Element::new("t:AdditionalProperties").child(property));
    let ids = folders.iter().fold(Element::new("m:FolderIds"), |ids, folder| ids.child(Element::new("t:FolderId").attr("Id", folder.as_str())));
    Element::new("m:GetFolder").child(shape).child(ids)
}

/// For each folder asked about, in order, the GUID of the mailbox that holds its items.
pub(crate) fn read_replicas(reply: &Reply, asked: &[FolderId]) -> Result<Vec<Option<String>>, Error> {
    let messages = reply.messages("GetFolder")?;
    // (More or fewer answers than questions: which is whose can't be told.)
    if messages.len() != asked.len() {
        return Err(Error::Unexpected);
    }
    Ok(messages.iter().zip(asked).map(|(message, folder)| message.ok().ok().and_then(|m| replica_of(m, folder.as_str()))).collect())
}

/// The replica mailbox of an answer that names `folder`: the folder id the answer carries is
/// checked, not the answer's place alone — a server that answers the asked folders out of order
/// would otherwise pair every mailbox with the wrong folder, and each content read after it
/// would go by a swapped route. One that names another folder, or none, is left unrouted.
/// EWS ids are case-sensitive, so the answer's id must match exactly (#1270 review).
fn replica_of(message: &Node, folder: &str) -> Option<String> {
    let node = message.child_in(MESSAGES, "Folders")?.children.first()?;
    let named = node.child_in(TYPES, "FolderId")?.attribute("Id")?;
    (named == folder).then(|| replica_guid(message)).flatten()
}

fn replica_guid(message: &Node) -> Option<String> {
    let folder = message.child_in(MESSAGES, "Folders")?.children.first()?;
    let value = folder.child_in(TYPES, "ExtendedProperty")?.child_in(TYPES, "Value")?;
    guid(&crate::b64::decode(value.text.trim(), 4096)?)
}

/// The first GUID of a replica list: its first 36 characters, `8-4-4-4-12` of hex digits.
pub(crate) fn guid(replicas: &[u8]) -> Option<String> {
    let first = replicas.get(..36)?;
    let hex = |(i, b): (usize, &u8)| if matches!(i, 8 | 13 | 18 | 23) { *b == b'-' } else { b.is_ascii_hexdigit() };
    first.iter().enumerate().all(hex).then(|| String::from_utf8_lossy(first).to_ascii_lowercase())
}

/// A content mailbox's address from a plain Autodiscover answer.
fn content_address(body: &[u8]) -> Option<String> {
    let root = xml::parse(body).ok()?;
    header_value(root.find(&["Response", "User"])?.text_of("AutoDiscoverSMTPAddress"))
}

impl<E: HttpExchange> Run<'_, E> {
    /// One Autodiscover request: the body of a plain success, and nothing for anything else. A
    /// server without the service is no failure of the run. A busy answer is waited out like any
    /// other request's: the FindFolder that follows would meet the same server, and a Retry-After
    /// worth a second is no price for the routing the run then asks with. The waits of all the
    /// run's route discovery share [`ROUTE_RETRY_BUDGET_MS`]; a wait that would pass it isn't
    /// taken, and no request follows on that server's heels either: the run stops busy
    /// (#1365 review).
    async fn autodiscover(&mut self, request: Result<HttpRequest, Error>) -> Result<Option<Vec<u8>>, Asked> {
        let Ok(request) = request else { return Ok(None) };
        let mut tries = 0u32;
        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(Asked::Stop(Stop::Cancelled));
            }
            let answer = match self.exchange.exchange(&request).await {
                Ok(answer) => answer,
                Err(_) => break,
            };
            if answer.status() == 200 && answer.body().len() <= request.max_response_bytes() {
                return Ok(Some(answer.body().to_vec()));
            }
            if matches!(answer.status(), 429 | 503) {
                // (Every busy answer is waited out before the run asks again or falls back —
                // the last one of the retries included, so no request follows on the server's
                // heels. The waits of all route discovery share one budget: a wait that would
                // pass it isn't taken, and the run stops busy rather than send the fallback
                // request into the backoff the server just asked for (#1365 review).)
                let ms = retry_after_ms(answer.retry_after());
                if self.route_retry_spent.saturating_add(ms) > ROUTE_RETRY_BUDGET_MS {
                    return Err(Asked::Stop(Stop::Busy(ms.div_ceil(1000).max(1))));
                }
                if !(self.wait)(ms) {
                    return Err(Asked::Stop(Stop::Cancelled));
                }
                self.route_retry_spent = self.route_retry_spent.saturating_add(ms);
                if tries >= BUSY_TRIES {
                    break;
                }
                tries = tries.saturating_add(1);
                continue;
            }
            break;
        }
        log::info!("ews public folders: Autodiscover didn't answer; asking without routing fields");
        Ok(None)
    }

    /// Where requests about the public folder tree go, when the server says.
    pub(crate) async fn hierarchy_route(&mut self, request: &EwsDirectoryRequest) -> Result<Option<Route>, Asked> {
        let ask = settings_request(self.client.endpoint(), &request.email, self.client.authorization());
        let route = self.autodiscover(ask).await?.as_deref().and_then(hierarchy_of);
        // (Whether, never where: the values are the organisation's.)
        log::info!("ews public folders: the folder tree is {}", if route.is_some() { "routed" } else { "asked without routing fields" });
        Ok(route)
    }

    /// Where requests about each picked folder's items go, kept in [`Run::routes`] by folder id.
    /// A folder whose mailbox can't be told is asked without the fields.
    pub(crate) async fn content_routes(&mut self, request: &EwsDirectoryRequest, hierarchy: Option<Route>) -> Result<(), Asked> {
        self.routes.clear();
        let Some(hierarchy) = hierarchy else { return Ok(()) };
        let Some((_, domain)) = request.email.trim().rsplit_once('@') else { return Ok(()) };
        let folders: Vec<FolderId> =
            request.public.iter().take(mailcraft_model::MAX_PUBLIC_FOLDERS).filter_map(|picked| FolderId::new(&picked.id)).collect();
        if folders.is_empty() {
            return Ok(());
        }
        self.route = Some(hierarchy);
        let get = replicas_of(&folders);
        let replicas = self.ask(&get, &|reply| read_replicas(reply, &folders)).await;
        self.route = None;
        let replicas = match replicas {
            Ok(replicas) => replicas,
            Err(Asked::Stop(stop)) => return Err(Asked::Stop(stop)),
            Err(_) => return Ok(()),
        };
        let mut asked: std::collections::HashMap<String, Option<Route>> = Default::default();
        for (folder, replica) in folders.iter().zip(replicas) {
            let Some(guid) = replica else { continue };
            if !asked.contains_key(&guid) {
                let ask = crate::oab::autodiscover_request(self.client.endpoint(), &format!("{guid}@{domain}"), self.client.authorization());
                let route = self.autodiscover(ask).await?.as_deref().and_then(content_address).map(|a| Route { anchor: a.clone(), mailbox: a });
                asked.insert(guid.clone(), route);
            }
            if let Some(Some(route)) = asked.get(&guid) {
                self.routes.insert(folder.as_str().to_owned(), route.clone());
            }
        }
        log::info!("ews public folders: {} of {} shown folders routed to their mailbox", self.routes.len(), folders.len());
        Ok(())
    }
}

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;
