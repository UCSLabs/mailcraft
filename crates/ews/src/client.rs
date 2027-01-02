// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The client: an endpoint, a credential and a version, and the operations over any
//! [`HttpExchange`].
//!
//! **The version** asked for is Exchange 2013's unless told otherwise. A server older than that
//! (Exchange 2010 knows no version after `Exchange2010_SP2`) refuses the request whole with
//! `ErrorInvalidServerVersion` (#1349), before it does anything with it; the request is then made
//! once more, asking for [`Version::FALLBACK`], and the client asks for that from then on. That is
//! one step down and no more: a server that refuses that version too gets its answer as it was.

use std::sync::atomic::{AtomicU8, Ordering};

use crate::error::{Error, ResponseCode};
use crate::folder::{DistinguishedFolder, FolderInfo, GetFolder};
use crate::http::{HttpExchange, HttpRequest, Secret, check_endpoint};
use crate::reply::Reply;
use crate::routing::Route;
use crate::soap::{Element, Version, envelope};

/// Speaks to one Exchange Web Services endpoint.
pub struct Client {
    endpoint: String,
    authorization: Secret,
    /// The version asked for ([`Version::index`]): lowered once when the server doesn't know it.
    version: AtomicU8,
}

impl Clone for Client {
    fn clone(&self) -> Self {
        Self { endpoint: self.endpoint.clone(), authorization: self.authorization.clone(), version: AtomicU8::new(self.version().index()) }
    }
}

impl std::fmt::Debug for Client {
    /// The version alone: no address and no credential.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client").field("version", &self.version()).finish()
    }
}

impl Client {
    /// A client for the service at `endpoint` (`https://mail.example.org/EWS/Exchange.asmx`; plain
    /// `http` only to this machine), sending `authorization` as the `Authorization` field.
    pub fn new(endpoint: &str, authorization: Secret) -> Result<Self, Error> {
        check_endpoint(endpoint)?;
        Ok(Self { endpoint: endpoint.to_owned(), authorization, version: AtomicU8::new(Version::default().index()) })
    }

    /// Asks for the schema of `version`.
    #[must_use]
    pub fn with_version(self, version: Version) -> Self {
        self.version.store(version.index(), Ordering::Relaxed);
        self
    }

    /// The version the client asks for now: the one it was made with, or [`Version::FALLBACK`]
    /// once the server has said it doesn't know that one.
    pub fn version(&self) -> Version {
        Version::from_index(self.version.load(Ordering::Relaxed))
    }

    /// The request for `operation`, ready to send.
    pub fn request(&self, operation: &Element) -> Result<HttpRequest, Error> {
        self.request_in(self.version(), operation)
    }

    fn request_in(&self, version: Version, operation: &Element) -> Result<HttpRequest, Error> {
        Ok(HttpRequest::soap(&self.endpoint, &self.authorization, envelope(version, operation))?)
    }

    /// Sends `operation` and judges the answer to the point of its response messages.
    pub async fn call<E: HttpExchange>(&self, exchange: &E, operation: &Element) -> Result<Reply, Error> {
        self.negotiated(exchange, operation, false, None, &mut false, &mut false, None).await
    }

    pub(crate) fn endpoint(&self) -> &str {
        &self.endpoint
    }

    pub(crate) fn authorization(&self) -> &Secret {
        &self.authorization
    }

    /// [`Client::call`] as one request and no more: no second try in an older version.
    pub(crate) async fn call_single<E: HttpExchange>(
        &self,
        exchange: &E,
        operation: &Element,
        route: Option<&Route>,
        heard: &mut bool,
    ) -> Result<Reply, Error> {
        let request = self.request(operation)?;
        let request = if operation.is_optional() { request.optional() } else { request };
        self.send(exchange, route.map_or(request.clone(), |route| route.on(request)), false, heard).await
    }

    /// [`Client::call`] for a request about a public folder, with the fields that route it.
    /// `again` is set when this call was sent a second time, in an older version; `heard` when the
    /// service answered any of its requests ([`Client::send`]).
    pub(crate) async fn call_routed<E: HttpExchange>(
        &self,
        exchange: &E,
        operation: &Element,
        route: Option<&Route>,
        again: &mut bool,
        heard: &mut bool,
    ) -> Result<Reply, Error> {
        self.negotiated(exchange, operation, false, route, again, heard, None).await
    }

    /// [`Client::call`] for an answer that carries a message whole: it may weigh `room`, at most
    /// what any answer may ([`crate::http::MAX_RESPONSE_LIMIT`]).
    pub async fn call_whole<E: HttpExchange>(&self, exchange: &E, operation: &Element, room: usize) -> Result<Reply, Error> {
        self.negotiated(exchange, operation, false, None, &mut false, &mut false, Some(room)).await
    }

    /// [`Client::call_whole`], with `heard` set when the service answered ([`Client::send`]).
    pub(crate) async fn call_whole_heard<E: HttpExchange>(
        &self,
        exchange: &E,
        operation: &Element,
        room: usize,
        heard: &mut bool,
    ) -> Result<Reply, Error> {
        self.negotiated(exchange, operation, false, None, &mut false, heard, Some(room)).await
    }

    /// [`Client::call`] for an operation that makes or sends something (`CreateItem`, `SendItem`,
    /// a move): the request is marked so that the program never sends it twice
    /// ([`HttpRequest::once`]), and an answer lost after it went out is [`TransportError::Lost`].
    pub async fn call_once<E: HttpExchange>(&self, exchange: &E, operation: &Element) -> Result<Reply, Error> {
        self.negotiated(exchange, operation, true, None, &mut false, &mut false, None).await
    }

    /// [`Client::call_once`], with `heard` set when the service answered ([`Client::send`]).
    pub(crate) async fn call_once_heard<E: HttpExchange>(&self, exchange: &E, operation: &Element, heard: &mut bool) -> Result<Reply, Error> {
        self.negotiated(exchange, operation, true, None, &mut false, heard, None).await
    }

    /// Sends `operation` in the version asked for now, and once more in [`Version::FALLBACK`] when
    /// the server says it doesn't know that version. (Making it again is safe even for a request
    /// that is never sent twice: a server judges the version in the header before it reads the
    /// operation, so nothing of it was done.)
    /// `route` adds the fields that point the request at a public folder; `again` and `heard` are
    /// set as [`Client::call_routed`] tells; `whole`: the answer carries a message whole, and may
    /// weigh so much.
    async fn negotiated<E: HttpExchange>(
        &self,
        exchange: &E,
        operation: &Element,
        once: bool,
        route: Option<&Route>,
        again: &mut bool,
        heard: &mut bool,
        whole: Option<usize>,
    ) -> Result<Reply, Error> {
        let asked = self.version();
        let request = |version| {
            let request = self.request_in(version, operation)?;
            let request = if let Some(room) = whole { request.with_larger_response_limit(room) } else { request };
            let request = if once { request.once() } else { request };
            // (The optional word carries to the older-version resend too: the same request
            // asked again is no more the run's own sign-in trouble than the first was.)
            let request = if operation.is_optional() { request.optional() } else { request };
            Ok::<_, Error>(match route {
                Some(route) => route.on(request),
                None => request,
            })
        };
        // A batch of changes is answered item by item: a busy item beside items that were done is
        // its own ([`Reply::busy_with_nothing_done`]).
        let batch = matches!(operation.name(), "m:MoveItem" | "m:CopyItem" | "m:DeleteItem");
        // (The first request's answer that the version is unknown is the service's too: it stays
        // heard whatever the request in the older version brings, CodeRabbit on #1270.)
        match self.send(exchange, request(asked)?, batch, heard).await {
            Err(Error::Server(ResponseCode::InvalidServerVersion)) if asked > Version::FALLBACK => {
                // (Another request of the same client may have lowered it already: either way it is the fallback.)
                if self.version.compare_exchange(asked.index(), Version::FALLBACK.index(), Ordering::Relaxed, Ordering::Relaxed).is_ok() {
                    log::info!("ews: the server doesn't know {}; asking for {} from now on", asked.as_str(), Version::FALLBACK.as_str());
                }
                *again = true;
                self.send(exchange, request(Version::FALLBACK)?, batch, heard).await
            }
            other => other,
        }
    }

    /// One request sent and its answer judged. `heard` is set when the answer is the service's own —
    /// a SOAP envelope in a `200` or a `500`: an answer, a fault, a busy fault — which the sign-in
    /// was taken to get; never by a refusal, a bare `429` or `503` that a gateway may send, or
    /// anything that isn't SOAP (CodeRabbit on #1270).
    async fn send<E: HttpExchange>(&self, exchange: &E, request: HttpRequest, batch: bool, heard: &mut bool) -> Result<Reply, Error> {
        let response = exchange.exchange(&request).await?;
        // A bare 503 to a request that is never sent twice is no word of the service: it may have
        // been done (something in front of the server gave up on it). A SOAP `ErrorServerBusy`
        // comes before anything is done, and so does a 429, which says that there were too many
        // requests and this one was turned away (RFC 6585 section 4): both are waited out and
        // asked again.
        if !request.is_repeatable() && response.status() == 503 && !matches!(Reply::parse(response.body()), Err(Error::Busy { .. })) {
            return Err(Error::Status(response.status()));
        }
        let judged = Reply::judge(&response, request.max_response_bytes());
        if matches!(response.status(), 200 | 500) && matches!(judged, Ok(_) | Err(Error::Server(_) | Error::Busy { .. })) {
            *heard = true;
            // (Told at once: a request asked again, in an older version, is no more the account's
            // first, CodeRabbit on #3184.)
            exchange.sign_in_answered();
        }
        let reply = judged?;
        match if batch { reply.busy_with_nothing_done() } else { reply.busy() } {
            Some(busy) => Err(busy),
            None => Ok(reply),
        }
    }

    /// The folders `get` asks for, one result each.
    pub async fn get_folders<E: HttpExchange>(&self, exchange: &E, get: &GetFolder) -> Result<Vec<Result<FolderInfo, Error>>, Error> {
        get.answer(&self.call(exchange, &get.element()).await?)
    }

    /// The people of the organisation's address list for one text (#1262): `ResolveNames`, which
    /// reads and changes nothing.
    pub async fn resolve_names<E: HttpExchange>(
        &self,
        exchange: &E,
        lookup: &crate::resolve::ResolveNames,
    ) -> Result<crate::resolve::Resolved, Error> {
        lookup.answer(&self.call(exchange, &lookup.element()).await?)
    }

    /// Tests the account: the Inbox can be had. It is `GetFolder` of the Inbox by its
    /// distinguished name, and nothing is changed by it.
    pub async fn check<E: HttpExchange>(&self, exchange: &E) -> Result<FolderInfo, Error> {
        let get = GetFolder::new(&[DistinguishedFolder::Inbox]);
        self.get_folders(exchange, &get).await?.into_iter().next().ok_or(Error::Unexpected)?
    }
}
