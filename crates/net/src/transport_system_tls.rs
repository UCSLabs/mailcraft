// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Windows' own TLS (Schannel), for the server of an account whose owner agreed to the older
//! encryption (CBC suites, no forward secrecy) it offers alone (#1881): the system still speaks
//! what rustls leaves out. Nothing else is different. The certificate gets the very check a
//! rustls connection gives it (the system's trust, or the one certificate the owner chose for the
//! account), so a refused one is the same question for the owner; and the handshake gets the very
//! time it would have had.

use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mailcraft_i18n::{Text, said};
use rustls::client::danger::ServerCertVerifier;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use schannel::schannel_cred::{Direction, Protocol, SchannelCred};
use schannel::tls_stream::{Builder, CertValidationResult, HandshakeError, TlsStream};

use super::{Io, Stream, handshake_problem};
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
}

impl Within {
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
        self.wait()?;
        self.tcp.read(buf)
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
    let mut stream = handshake(tcp, host, deadline, io, move |shown| checked(verifier.as_ref(), &name, &shown))?;
    let within = stream.get_mut();
    within.deadline = None;
    let wait = Some(io.max(Duration::from_millis(1)));
    within
        .tcp
        .set_read_timeout(wait)
        .and_then(|()| within.tcp.set_write_timeout(wait))
        .map_err(|_| failed(said!("the connection couldn't be set up")))?;
    Ok(Stream::over(Io::System(Box::new(stream))))
}

/// Whether the system's TLS gets as far as the certificate with the server `tcp` is connected to,
/// by `deadline`: the suites agreed on, which is all that is asked. A new connection, stopped at
/// the certificate whatever it is and dropped; nothing of the owner's goes over it.
pub(super) fn speaks(tcp: &TcpStream, host: &str, deadline: Instant, io: Duration) -> bool {
    let Ok(address) = tcp.peer_addr() else { return false };
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return false;
    }
    let Ok(probe) = TcpStream::connect_timeout(&address, left) else { return false };
    let reached = Arc::new(AtomicBool::new(false));
    let seen = reached.clone();
    let _ = handshake(probe, host, deadline, io, move |_| {
        seen.store(true, Ordering::Relaxed);
        Err(std::io::Error::other("only a look"))
    });
    reached.load(Ordering::Relaxed)
}

/// The handshake itself, the certificate decided by `check` (Schannel's own verdict is not used).
fn handshake(
    tcp: TcpStream,
    host: &str,
    deadline: Instant,
    io: Duration,
    check: impl Fn(CertValidationResult) -> std::io::Result<()> + Send + Sync + 'static,
) -> Result<TlsStream<Within>, NetError> {
    let failed = |reason: Text| NetError::Tls { host: host.to_string(), reason };
    // TLS 1.2 only, whatever the system would allow: never below the floor every connection keeps
    // (and TLS 1.3 has no CBC suites to come here for). Which of TLS 1.2's suites is the system's choice.
    let cred =
        SchannelCred::builder().enabled_protocols(&[Protocol::Tls12]).acquire(Direction::Outbound).map_err(|e| failed(handshake_problem(&e)))?;
    let mut builder = Builder::new();
    builder.domain(host).verify_callback(check);
    match builder.connect(cred, Within { tcp, deadline: Some(deadline), io }) {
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
