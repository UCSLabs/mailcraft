// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Windows' own TLS (Schannel), for the server of an account whose owner agreed to the older
//! encryption (AES with CBC, or with RSA or DHE key exchange) it offers alone (#1881): the system still speaks
//! what rustls leaves out. Nothing else is different. The certificate gets the very check a
//! rustls connection gives it (the system's trust, or the one certificate the owner chose for the
//! account), so a refused one is the same question for the owner; and the handshake gets the very
//! time it would have had.

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mailcraft_i18n::{Text, said};
use rustls::client::danger::ServerCertVerifier;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use schannel::schannel_cred::{Direction, Protocol, SchannelCred};
use schannel::tls_stream::{Builder, CertValidationResult, HandshakeError, TlsStream};

use super::{Io, Stream, handshake_problem, older_but_aes, spoken_by_rustls, suite_chosen};
use crate::NetError;

/// Most certificates of a chain handed to the check: a server's chain is a few.
const MAX_CHAIN: usize = 16;

/// The socket under a system TLS connection: while the handshake is under way, no read or write
/// waits longer than what is left of its time, so a server that sends a byte now and then gets no
/// longer than one that sends nothing. Afterwards it is the socket, as it is set.
pub(super) struct Within {
    pub(super) tcp: TcpStream,
    /// When the handshake's time is up; none once it is over.
    deadline: Option<Instant>,
    /// The longest one read or write waits.
    io: Duration,
    /// How many more reads of the socket the system's TLS may make before it is told the socket
    /// gave up (`None`: as many as it likes). Schannel reads the socket again and again until a
    /// record is whole; a watched read lets it have one, so that the one who watches is asked
    /// between each (what came of a record stays with Schannel for the next).
    pub(super) reads_left: Option<u32>,
    /// Where the first bytes the server sends are kept, for a look at the suite it chooses.
    answer: Option<Arc<Mutex<Vec<u8>>>>,
}

/// The most of a server's first bytes that is kept: its ServerHello up to the suite is less.
const MAX_ANSWER: usize = 128;

impl Within {
    pub(super) fn new(tcp: TcpStream, deadline: Option<Instant>, io: Duration) -> Within {
        Within { tcp, deadline, io, reads_left: None, answer: None }
    }

    fn wait(&self) -> std::io::Result<()> {
        let Some(deadline) = self.deadline else { return Ok(()) };
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        let wait = Some(self.io.min(left).max(Duration::from_millis(1)));
        self.tcp.set_read_timeout(wait).and_then(|()| self.tcp.set_write_timeout(wait))
    }
}

impl Read for Within {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if let Some(left) = self.reads_left.as_mut() {
            if *left == 0 {
                return Err(ErrorKind::TimedOut.into());
            }
            *left -= 1;
        }
        self.wait()?;
        let read = self.tcp.read(buf)?;
        if let Some(answer) = &self.answer {
            let mut kept = answer.lock().unwrap_or_else(|e| e.into_inner());
            let room = MAX_ANSWER.saturating_sub(kept.len());
            kept.extend(buf.iter().take(read.min(room)));
        }
        Ok(read)
    }
}

impl Write for Within {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.wait()?;
        self.tcp.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.tcp.flush()
    }
}

/// Shake hands over `tcp` by `deadline`, no read or write waiting longer than `io`, and check the
/// server's certificate against `host` with `verifier`: the check of the caller's rustls settings.
pub(super) fn secure<'a>(
    tcp: TcpStream,
    host: &str,
    verifier: Arc<dyn ServerCertVerifier>,
    deadline: Instant,
    io: Duration,
) -> Result<Stream<'a>, NetError> {
    let failed = |reason: Text| NetError::Tls { host: host.to_string(), reason };
    let name = ServerName::try_from(host.to_string()).map_err(|_| failed(said!("its name isn't one a certificate can be checked against")))?;
    let answer = Arc::new(Mutex::new(Vec::new()));
    let mut within = Within::new(tcp, Some(deadline), io);
    within.answer = Some(answer.clone());
    let mut stream = handshake(within, host, move |shown| checked(verifier.as_ref(), &name, &shown))?;
    // Only AES, whatever the system is set to allow; nothing has been sent over it yet.
    if !suite_chosen(&answer.lock().unwrap_or_else(|e| e.into_inner())).is_some_and(older_but_aes) {
        return Err(failed(handshake_problem(&std::io::Error::new(
            ErrorKind::InvalidData,
            rustls::Error::AlertReceived(rustls::AlertDescription::InsufficientSecurity),
        ))));
    }
    let within = stream.get_mut();
    within.answer = None;
    within.deadline = None;
    let wait = Some(io.max(Duration::from_millis(1)));
    within
        .tcp
        .set_read_timeout(wait)
        .and_then(|()| within.tcp.set_write_timeout(wait))
        .map_err(|_| failed(said!("the connection couldn't be set up")))?;
    Ok(Stream::over(Io::System(Box::new(stream))))
}

/// A new connection to the server at `address`, by `deadline`, set up as the first one was.
pub(super) fn reconnect(address: &SocketAddr, deadline: Instant) -> Option<TcpStream> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return None;
    }
    let tcp = TcpStream::connect_timeout(address, left).ok()?;
    let _ = tcp.set_nodelay(true);
    Some(tcp)
}

/// Whether the server at `address`, which refused rustls twice, offers the system's TLS only older
/// encryption: a handshake on a new connection, by `deadline`, comes to its end, with a certificate
/// `verifier` takes for `host`, and the suite the server chose, of all the system's, is one rustls
/// leaves out (and AES still). Anything less is no evidence (#2934 review): whoever sits on the
/// network can answer with a suite and a certificate of their own, or show the server's, but can't
/// end the handshake without its key. The connection is dropped then; nothing of the owner's goes
/// over it.
pub(super) fn offers_only_older(address: &SocketAddr, host: &str, verifier: Arc<dyn ServerCertVerifier>, deadline: Instant, io: Duration) -> bool {
    let Ok(name) = ServerName::try_from(host.to_string()) else { return false };
    let Some(probe) = reconnect(address, deadline) else { return false };
    let answer = Arc::new(Mutex::new(Vec::new()));
    let mut within = Within::new(probe, Some(deadline), io);
    within.answer = Some(answer.clone());
    let ended = handshake(within, host, move |shown| checked(verifier.as_ref(), &name, &shown)).is_ok();
    let answer = answer.lock().unwrap_or_else(|e| e.into_inner());
    ended && suite_chosen(&answer).is_some_and(|suite| older_but_aes(suite) && !spoken_by_rustls(suite))
}

/// The handshake itself, the certificate decided by `check` (Schannel's own verdict is not used).
fn handshake(
    within: Within,
    host: &str,
    check: impl Fn(CertValidationResult) -> std::io::Result<()> + Send + Sync + 'static,
) -> Result<TlsStream<Within>, NetError> {
    let failed = |reason: Text| NetError::Tls { host: host.to_string(), reason };
    // TLS 1.2 only, whatever the system would allow: never below the floor every connection keeps
    // (and TLS 1.3 has no CBC suites to come here for). Which of TLS 1.2's suites is
    // the system's and the server's choice, held to AES by the callers.
    let cred =
        SchannelCred::builder().enabled_protocols(&[Protocol::Tls12]).acquire(Direction::Outbound).map_err(|e| failed(handshake_problem(&e)))?;
    let mut builder = Builder::new();
    builder.domain(host).verify_callback(check);
    match builder.connect(cred, within) {
        Ok(stream) => Ok(stream),
        Err(HandshakeError::Failure(e)) => Err(failed(handshake_problem(&e))),
        Err(HandshakeError::Interrupted(_)) => Err(failed(said!("the server took too long"))),
    }
}

/// The certificate the server showed, and the chain the system built up from it, checked by
/// `verifier` for `name` as a rustls handshake would have it checked.
fn checked(verifier: &dyn ServerCertVerifier, name: &ServerName<'static>, shown: &CertValidationResult) -> std::io::Result<()> {
    let refused = |why: String| std::io::Error::new(ErrorKind::InvalidData, why);
    let chain = shown.chain().ok_or_else(|| refused("the server showed no certificate".into()))?;
    let mut certificates = chain.certificates().take(MAX_CHAIN).map(|certificate| CertificateDer::from(certificate.to_der().to_vec()));
    let end_entity = certificates.next().ok_or_else(|| refused("the server showed no certificate".into()))?;
    let intermediates: Vec<CertificateDer<'static>> = certificates.collect();
    verifier.verify_server_cert(&end_entity, &intermediates, name, &[], UnixTime::now()).map(|_| ()).map_err(|e| refused(e.to_string()))
}
