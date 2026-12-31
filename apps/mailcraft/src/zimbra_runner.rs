// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The host's side of a Zimbra account: `mailcraft-zimbra` runs its requests over [`Transport`],
//! which is one HTTPS exchange of `mailcraft_net::https` at a time, on a thread of the run's own,
//! and the pieces of the run reach the window through a channel.
//!
//! **The credential** is the password the window hands over with the job, with the code of a
//! second step when the owner typed one, or the trusted device's token. They live in memory for
//! the length of the run, are not written anywhere, and are in no log line. What the sign-in brings
//! to be kept (a trusted-device token) goes back to the window through the job's slot, never
//! through a piece.
//!
//! **The certificate.** The system's trust first; a certificate the system doesn't trust is accepted
//! only when it is exactly the one the account trusts (its fingerprint). When it is not accepted the
//! first request does not go, so no password has gone either, and the run's last piece carries the
//! question (`ZimbraMailResult::untrusted`).

use std::future::{Future, ready};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};

use mailcraft_model::sync::{GraphFetchResult, ZimbraMailResult};
use mailcraft_net::{CertificateProblem, NetError};
use mailcraft_ui_egui::zimbra_mail::{ZimbraFetchJob, ZimbraJob, ZimbraRevokeJob};
use mailcraft_zimbra::{Credentials, HttpExchange, HttpRequest, HttpResponse, Secret, TransportError};

/// One HTTPS exchange after another with the server of one account.
pub(crate) struct Transport {
    /// The fingerprint of the certificate the account trusts besides the system's; empty for none.
    trusted: String,
    /// Why the server's certificate was not accepted, when that is what stopped an exchange.
    stopped_at: Mutex<Option<CertificateProblem>>,
}

impl Transport {
    pub(crate) fn new(trusted: &str) -> Self {
        Self { trusted: trusted.trim().to_owned(), stopped_at: Mutex::new(None) }
    }

    /// What the certificate question is, when the run was stopped by one.
    pub(crate) fn problem(&self) -> Option<CertificateProblem> {
        self.stopped_at.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).clone()
    }

    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let fields: Vec<(&str, &str)> = request.fields().collect();
        let ask = mailcraft_net::https::Request {
            method: request.method().as_str(),
            url: request.url(),
            fields: &fields,
            body: request.body(),
            max_response: request.max_response_bytes(),
            trusted: &self.trusted,
        };
        // Which request ran and how it was answered, by name only: no bodies, no headers — a
        // request's body holds the sign-in's secrets and an answer's holds the mail itself.
        let named = || request.url().split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("");
        match mailcraft_net::https::send(&ask) {
            Ok(answer) => {
                // A refused request's fault code says which refusal it was (mail.NO_SUCH_ITEM,
                // service.AUTH_EXPIRED): the code alone, never the reason's text.
                let code = (answer.status >= 400)
                    .then(|| serde_json::from_slice::<serde_json::Value>(&answer.body).ok())
                    .flatten()
                    .and_then(|v| v.pointer("/Body/Fault/Detail/Error/Code").and_then(|c| c.as_str().map(str::to_string)))
                    .unwrap_or_default();
                // A search's query is its own ids (`inid:"<folder>"`, `item:{<ids>}`): which
                // folder the run is at, and which of them the server no longer has on a fault.
                // Held short, and of no other request.
                let query = (named() == "SearchRequest")
                    .then(|| serde_json::from_slice::<serde_json::Value>(request.body()).ok())
                    .flatten()
                    .and_then(|v| v.pointer("/Body/SearchRequest/query").and_then(|q| q.as_str().map(|s| s.chars().take(96).collect::<String>())))
                    // (Unquoted, so the log's own privacy pass keeps it: the ids themselves.)
                    .map(|q| format!(" query={}", q.replace('"', "")))
                    .unwrap_or_default();
                if code.is_empty() {
                    log::debug!("zimbra {} {} -> {}{}", request.method().as_str(), named(), answer.status, query);
                    // A probe by item id's hits: their shape (id and folder only, never a
                    // subject or preview), so an answer the run can't read shows why.
                    if answer.status == 200
                        && query.contains("item:{")
                        && let Ok(body) = serde_json::from_slice::<serde_json::Value>(&answer.body)
                    {
                        let hits: Vec<String> = body
                            .pointer("/Body/SearchResponse/m")
                            .and_then(|m| m.as_array().map(Vec::as_slice).or_else(|| m.as_object().map(|_| std::slice::from_ref(m))))
                            .unwrap_or_default()
                            .iter()
                            .map(|m| {
                                format!(
                                    "{}:l={:?} keys={:?}",
                                    m.get("id").and_then(|v| v.as_str()).unwrap_or("?"),
                                    m.get("l"),
                                    m.as_object().map(|o| o.keys().collect::<Vec<_>>()).unwrap_or_default()
                                )
                            })
                            .collect();
                        log::debug!("zimbra probe hits: {hits:?}");
                    }
                } else {
                    log::debug!("zimbra {} {} -> {} ({code}){query}", request.method().as_str(), named(), answer.status);
                }
                let mut response = HttpResponse::new(answer.status, answer.body);
                if let Some(location) = &answer.location {
                    response = response.with_field("Location", location);
                }
                if let Some(wait) = &answer.retry_after {
                    response = response.with_field("Retry-After", wait);
                }
                if let Some(content_type) = &answer.content_type {
                    response = response.with_field("Content-Type", content_type);
                }
                Ok(response)
            }
            Err(error) => {
                let after_write = !request.is_repeatable()
                    && !matches!(error, NetError::Connect { .. } | NetError::Certificate(_) | NetError::Tls { .. } | NetError::Config(_));
                let judged = match error {
                    NetError::Certificate(problem) => {
                        *self.stopped_at.lock().unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(*problem);
                        TransportError::Tls
                    }
                    NetError::Tls { .. } => TransportError::Tls,
                    NetError::Connect { .. } => TransportError::Unreachable,
                    _ => TransportError::Other,
                };
                // Which kind of failure only: a certificate's or a connection's own words stay out.
                let judged = if after_write { TransportError::Lost } else { judged };
                log::debug!("zimbra {} {} -> transport error: {judged:?}", request.method().as_str(), named());
                Err(judged)
            }
        }
    }
}

impl HttpExchange for Transport {
    fn exchange(&self, request: &HttpRequest) -> impl Future<Output = Result<HttpResponse, TransportError>> {
        // (The call blocks, on the run's own thread.)
        ready(self.send(request))
    }
}

/// The last piece of a run, with the certificate question in it when a certificate stopped the run.
fn settled(mut piece: ZimbraMailResult, problem: Option<&CertificateProblem>) -> ZimbraMailResult {
    let Some(problem) = problem.filter(|_| !piece.partial) else { return piece };
    piece.whole = false;
    piece.errors.clear();
    if problem.can_be_trusted() {
        piece.untrusted = problem.info().fingerprint.clone();
    } else {
        piece.errors.push(format!("{problem}"));
    }
    piece
}

/// What a job signs in with. One copy of each text is made here, into the secrets the host's
/// `Credentials` is built of (its `Secret` is another type than the window's).
fn credentials(
    secret: &mailcraft_model::secret::Secret,
    code: Option<&mailcraft_model::secret::Secret>,
    trusted: Option<&(mailcraft_model::secret::Secret, String)>,
    session: Option<&mailcraft_model::secret::Secret>,
) -> Credentials {
    Credentials {
        password: Secret::new(secret.as_str()),
        code: code.map(|code| Secret::new(code.as_str())),
        trusted: trusted.map(|(token, device)| (Secret::new(token.as_str()), device.clone())),
        session: session.map(|s| Secret::new(s.as_str())),
    }
}

/// Runs a Zimbra run on a thread of its own, handing the pieces to the window as they come.
pub(crate) fn run_mail(job: ZimbraJob, wake: &egui::Context) -> Receiver<ZimbraMailResult> {
    let (tx, rx) = sync_channel(8);
    let wake = wake.clone();
    let spawned = std::thread::Builder::new().name("zimbra send/receive".into()).spawn(move || {
        let ZimbraJob { request, secret, code, trusted, session, session_back, trust, cancel } = job;
        // The address is checked again before a password is sent to it: the mailbox file that
        // carried it is hostile too.
        if let Err(why) = mailcraft_model::ZimbraServer::check_url(request.url.trim()) {
            let mut piece = ZimbraMailResult { account: request.account, ..ZimbraMailResult::default() };
            piece.errors.push(format!("The Zimbra server's address {why}"));
            let _ = tx.send(piece);
            return;
        }
        let transport = Transport::new(&request.trusted);
        let credentials = credentials(&secret, code.as_ref(), trusted.as_ref(), session.as_ref());
        // The trust the sign-in brought is in the slot before any piece, so that the window finds it
        // with the next one.
        let account = request.account;
        let sent_trusted = trusted.is_some();
        let sent_device = trusted.as_ref().map(|(_, device)| device.len()).unwrap_or(0);
        let mut keep = |token: &Secret, brought: &mailcraft_zimbra::Trust| {
            if let Some(trusted) = &brought.token
                && !brought.device.is_empty()
                && let Ok(mut slot) = trust.lock()
            {
                *slot = Some((mailcraft_model::secret::Secret::new(trusted.expose()), brought.device.clone()));
            }
            if brought.lifetime > 0
                && let Ok(mut slot) = session_back.lock()
            {
                *slot = Some((mailcraft_model::secret::Secret::new(token.expose()), brought.lifetime));
            }
            log::debug!(
                "zimbra sign-in, account {account}: sent trusted token: {sent_trusted}, device id length sent: {sent_device}, kept session used: {}, answer brought trusted token: {}, device id length brought: {}",
                brought.kept_session,
                brought.token.is_some(),
                brought.device.len()
            );
        };
        crate::block_on::block_on(mailcraft_zimbra::sync_mail(&transport, &request, &credentials, &cancel, &mut keep, &mut |piece| {
            let piece = settled(piece, transport.problem().as_ref());
            if tx.send(piece).is_err() {
                cancel.store(true, Ordering::Relaxed);
            }
            wake.request_repaint();
        }));
    });
    if let Err(e) = spawned {
        log::error!("couldn't start Send/Receive for a Zimbra account: {e}");
    }
    rx
}

/// Gives a Zimbra account's trusted device back to its server on a thread of its own:
/// one sign-in and `RevokeTrustedDeviceRequest`, fire and forget. Only whether it went through
/// is said — no address, name or secret is ever written to a log.
pub(crate) fn run_revoke(job: ZimbraRevokeJob) {
    let spawned = std::thread::Builder::new().name("zimbra trusted device".into()).spawn(move || {
        let ZimbraRevokeJob { url, email, username, trusted_certificate, secret, trusted } = job;
        // The address is checked again before a password is sent to it: the mailbox file that
        // carried it is hostile too.
        if mailcraft_model::ZimbraServer::check_url(url.trim()).is_err() {
            log::warn!("a Zimbra account's trusted device could not be given back");
            return;
        }
        log::debug!(
            "zimbra revoke: trusted token length {}, device id length {}, password present: {}",
            trusted.0.as_str().len(),
            trusted.1.len(),
            !secret.as_str().is_empty()
        );
        let transport = Transport::new(&trusted_certificate);
        let credentials = Credentials {
            password: Secret::new(secret.as_str()),
            trusted: Some((Secret::new(trusted.0.as_str()), trusted.1)),
            ..Credentials::default()
        };
        let done =
            crate::block_on::block_on(mailcraft_zimbra::revoke_trust(&transport, &url, &username, &email, &credentials, &AtomicBool::new(false)));
        match done {
            Ok(()) => log::info!("a Zimbra account's trusted device was given back"),
            // The phase and the error's own words are fixed texts: no address, name or secret.
            Err(e) => log::warn!("a Zimbra account's trusted device could not be given back while {}: {}", e.phase, e.error),
        }
    });
    if let Err(e) = spawned {
        log::error!("couldn't give a Zimbra account's trusted device back: {e}");
    }
}

/// Fetches messages of a Zimbra account whole on a thread of its own.
pub(crate) fn run_fetch(job: ZimbraFetchJob, wake: &egui::Context) -> Receiver<GraphFetchResult> {
    let (tx, rx) = std::sync::mpsc::channel();
    let wake = wake.clone();
    let spawned = std::thread::Builder::new().name("zimbra message download".into()).spawn(move || {
        let ZimbraFetchJob { request, secret, trusted, session, session_back, trust, cancel } = job;
        if let Err(why) = mailcraft_model::ZimbraServer::check_url(request.url.trim()) {
            let mut result = GraphFetchResult { account: request.account, ..GraphFetchResult::default() };
            result.errors.push(format!("The Zimbra server's address {why}"));
            let _ = tx.send(result);
            return;
        }
        let transport = Transport::new(&request.trusted);
        let credentials = credentials(&secret, None, trusted.as_ref(), session.as_ref());
        let account = request.account;
        let sent_trusted = trusted.is_some();
        let sent_device = trusted.as_ref().map(|(_, device)| device.len()).unwrap_or(0);
        let mut keep = |token: &Secret, brought: &mailcraft_zimbra::Trust| {
            if let Some(trusted) = &brought.token
                && !brought.device.is_empty()
                && let Ok(mut slot) = trust.lock()
            {
                *slot = Some((mailcraft_model::secret::Secret::new(trusted.expose()), brought.device.clone()));
            }
            if brought.lifetime > 0
                && let Ok(mut slot) = session_back.lock()
            {
                *slot = Some((mailcraft_model::secret::Secret::new(token.expose()), brought.lifetime));
            }
            log::debug!(
                "zimbra sign-in, account {account}: sent trusted token: {sent_trusted}, device id length sent: {sent_device}, kept session used: {}, answer brought trusted token: {}, device id length brought: {}",
                brought.kept_session,
                brought.token.is_some(),
                brought.device.len()
            );
        };
        let mut result = crate::block_on::block_on(mailcraft_zimbra::fetch_messages(&transport, &request, &credentials, &cancel, &mut keep));
        if let Some(problem) = transport.problem() {
            result.errors.insert(0, format!("Couldn't download the messages from the server: {problem}"));
        }
        let _ = tx.send(result);
        wake.request_repaint();
    });
    if let Err(e) = spawned {
        log::error!("couldn't start a download for a Zimbra account: {e}");
    }
    rx
}
