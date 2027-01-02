// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Routing of public folder requests (#1263), after Microsoft's "Route public folder hierarchy
//! requests".
//!
//! A request about the public folder tree names the hierarchy mailbox in two header fields. Where
//! they are comes from Autodiscover, asked at the host of the account's Exchange Web Services
//! address and nowhere else, as for the address book ([`crate::oab`]): the sign-in goes to the
//! account's server alone. `GetUserSettings` says the hierarchy's two values. Nothing of it is
//! kept after the run. A server that doesn't say any of this is asked without the fields.

use std::sync::atomic::Ordering;

use mailcraft_model::sync::EwsDirectoryRequest;

use crate::error::Error;
use crate::http::{HttpExchange, HttpRequest, Method, Secret};
use crate::run::{Asked, Run, Stop};
use crate::soap::SOAP;
use crate::xml::{self, Node};

/// The namespace of the SOAP Autodiscover service.
const AUTODISCOVER: &str = "http://schemas.microsoft.com/exchange/2010/Autodiscover";
const ADDRESSING: &str = "http://www.w3.org/2005/08/addressing";
/// The largest Autodiscover answer read.
const MAX_ANSWER: usize = 256 * 1024;
/// The longest header value taken from a server.
const MAX_VALUE: usize = 320;

/// The two values that name the public folder mailbox a hierarchy request is for.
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

impl<E: HttpExchange> Run<'_, E> {
    /// One Autodiscover request: the body of a plain success, and nothing for anything else. A
    /// server without the service is no failure of the run.
    async fn autodiscover(&mut self, request: Result<HttpRequest, Error>) -> Result<Option<Vec<u8>>, Asked> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Asked::Stop(Stop::Cancelled));
        }
        let Ok(request) = request else { return Ok(None) };
        match self.exchange.exchange(&request).await {
            Ok(answer) if answer.status() == 200 && answer.body().len() <= request.max_response_bytes() => Ok(Some(answer.body().to_vec())),
            _ => {
                log::info!("ews public folders: Autodiscover didn't answer; asking without routing fields");
                Ok(None)
            }
        }
    }

    /// Where requests about the public folder tree go, when the server says.
    pub(crate) async fn hierarchy_route(&mut self, request: &EwsDirectoryRequest) -> Result<Option<Route>, Asked> {
        let ask = settings_request(self.client.endpoint(), &request.email, self.client.authorization());
        let route = self.autodiscover(ask).await?.as_deref().and_then(hierarchy_of);
        // (Whether, never where: the values are the organisation's.)
        log::info!("ews public folders: the folder tree is {}", if route.is_some() { "routed" } else { "asked without routing fields" });
        Ok(route)
    }
}

#[cfg(test)]
#[path = "routing_tests.rs"]
mod tests;
