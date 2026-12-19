// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message whole, as the RFC 5322 text it is: from its REST address
//! (`<server>/service/home/~/?id=<item>&auth=co`), with the sign-in token in the `ZM_AUTH_TOKEN`
//! cookie, the one way the REST service takes it but in the address, where it would be written to
//! the server's logs.

use crate::error::Error;
use crate::http::{HttpRequest, HttpResponse, Method, RESPONSE_LIMIT, Secret};

/// The request for message `id` whole: an own id, or one of a mailbox mounted into this one's
/// tree (`<account id>:<item id>`, as the REST service takes them).
pub fn request(base: &str, token: &Secret, id: &str) -> Result<HttpRequest, Error> {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let ok = match id.split_once(':') {
        None => digits(id),
        Some((zid, rid)) => !zid.is_empty() && zid.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) && digits(rid),
    };
    if !ok {
        return Err(Error::NoSuchItem);
    }
    let url = format!("{}/service/home/~/?id={id}&auth=co", base.trim_end_matches('/'));
    let cookie = Secret::new(&format!("ZM_AUTH_TOKEN={}", token.expose()));
    let fields = [("Cookie", cookie.expose()), ("Accept", "message/rfc822")];
    Ok(HttpRequest::new(Method::Get, &url, &fields, Vec::new())?.with_larger_response_limit(RESPONSE_LIMIT))
}

/// Whether a successful answer was sent as a web page and not as a message. A message whose own
/// text is HTML is not: the service sends it as a message all the same.
fn sent_as_page(response: &HttpResponse) -> bool {
    let kind = response.header("Content-Type").unwrap_or_default().trim().to_ascii_lowercase();
    kind.starts_with("text/html") || kind.starts_with("application/xhtml")
}

/// Whether a successful answer begins as an HTML document does, which a message (it begins with
/// a header field) never does.
fn begins_as_page(response: &HttpResponse) -> bool {
    let start: Vec<u8> = response.body().iter().copied().skip_while(u8::is_ascii_whitespace).take(14).map(|b| b.to_ascii_lowercase()).collect();
    start.starts_with(b"<!doctype html") || start.starts_with(b"<html")
}

/// The message's text, or what went wrong. The response is taken over, so its body moves into
/// the result rather than being copied while the whole answer is still held.
pub fn answer(response: HttpResponse) -> Result<Vec<u8>, Error> {
    match response.status() {
        // A page where the message should be is what a server, or a proxy in front of it, answers
        // when it doesn't take the sign-in: kept as the message's text, the message would never
        // be asked for again.
        200 if sent_as_page(&response) => Err(Error::AuthRefused),
        // What only begins as a page is no message either, but may as well be a stored message
        // that is broken: it says nothing of the sign-in, which the owner would be asked for
        // again on every run.
        200 if begins_as_page(&response) => Err(Error::Unreadable),
        200 if !response.body().is_empty() => Ok(response.into_body()),
        200 => Err(Error::Unreadable),
        401 | 403 => Err(Error::AuthRefused),
        404 => Err(Error::NoSuchItem),
        429 | 503 => Err(Error::Busy(response.retry_after_seconds().unwrap_or(30).clamp(1, 3600))),
        status => Err(Error::Status(status)),
    }
}
