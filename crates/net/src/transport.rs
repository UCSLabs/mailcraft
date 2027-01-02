// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Connections: TCP with timeouts, and TLS (rustls, the `ring` provider, the system's certificate check).
//!
//! Nothing here waits for ever. Connecting has a time limit, and so has the handshake; every
//! read and every write gives up after [`IO_TIMEOUT`] of silence; and a command with its answer
//! gets [`COMMAND_TIMEOUT`] and a second more for every [`BYTES_PER_SECOND`] bytes that moved (at
//! most [`MAX_EXTRA_SECONDS`] more), so that a server which lets a byte through now and then can't keep the thread either. A
//! connection can also be told to [`watch`](Stream::watch) a flag, and then stops at the next
//! read or write once the flag is set.

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use mailcraft_model::{Security, Server};
use rustls::client::danger::ServerCertVerifier;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, StreamOwned};

use crate::NetError;
use crate::https::OlderEncryption;
use crate::port_hint::Mismatch;
use mailcraft_i18n::{Text, said};

/// How long connecting may take, over all of a server's addresses.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
/// How long one read or write may take, so a dead server can't hang the thread.
pub(crate) const IO_TIMEOUT: Duration = Duration::from_secs(60);
/// How long a command and its answer may take when nothing much moves...
const COMMAND_TIMEOUT: Duration = Duration::from_secs(300);
/// ...and how many bytes have to move for it to be given another second: a large message over a
/// slow line takes the time it takes.
const BYTES_PER_SECOND: u64 = 1024;
/// The most seconds that moved bytes add to a command's time, so that a server which keeps
/// sending can't keep the thread for ever.
const MAX_EXTRA_SECONDS: u64 = 1800;
/// How long a command may take when `moved` bytes have gone through it: its patience, and a second
/// more for every [`BYTES_PER_SECOND`] bytes, up to [`MAX_EXTRA_SECONDS`] more.
fn allowed_time(patience: Duration, moved: u64) -> Duration {
    patience.saturating_add(Duration::from_secs((moved / BYTES_PER_SECOND).min(MAX_EXTRA_SECONDS)))
}

/// How long the TLS handshake may take.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);
/// How often a handshake that can be stopped looks at its flag.
const ABORT_LOOK: Duration = Duration::from_millis(250);
/// How long saying goodbye may take: nobody waits for the answer.
const FAREWELL_TIMEOUT: Duration = Duration::from_secs(5);
/// Most addresses of one server that are tried.
const MAX_ADDRESSES: usize = 8;

/// What a read or a write fails with once the flag its connection [watches](Stream::watch) is set.
pub(crate) const STOPPED: &str = "Send/Receive was stopped";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Service {
    Imap,
    Smtp,
    /// A web server: the token endpoint of an OAuth sign-in, a name server that answers over HTTPS.
    Http,
}

/// How long a connection waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Patience {
    /// For connecting, over all of the server's addresses.
    pub(crate) connect: Duration,
    /// For one read or write.
    pub(crate) io: Duration,
    /// For a command and its answer, before the bytes that moved are counted in.
    pub(crate) command: Duration,
    /// For the TLS handshake.
    pub(crate) handshake: Duration,
    /// When connecting and the handshake together are to be over, if they have one time between them.
    pub(crate) until: Option<Instant>,
}

/// Which of the addresses a name has may be connected to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Any of them (only those of this machine without encryption).
    Any,
    /// Only the public internet's ([`crate::pictures::is_public`]), and none when one of them
    /// isn't: a name that points both at the internet and into the owner's network is up to
    /// no good. For a host the owner neither typed nor agreed to.
    Public,
}

impl Default for Patience {
    fn default() -> Self {
        Patience { connect: CONNECT_TIMEOUT, io: IO_TIMEOUT, command: COMMAND_TIMEOUT, handshake: HANDSHAKE_TIMEOUT, until: None }
    }
}

enum Io {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
    /// Windows' own TLS (Schannel), for the server of an account whose owner agreed to its older
    /// encryption ([`OlderEncryption::Agreed`]): it still speaks the suites (CBC) that rustls
    /// leaves out. The certificate gets the check rustls gives it ([`system_tls`]).
    #[cfg(windows)]
    System(Box<schannel::tls_stream::TlsStream<system_tls::Within>>),
}

impl Io {
    /// The socket under the connection, whichever way it is encrypted.
    fn tcp(&self) -> &TcpStream {
        match self {
            Io::Plain(tcp) => tcp,
            Io::Tls(tls) => &tls.sock,
            #[cfg(windows)]
            Io::System(tls) => &tls.get_ref().tcp,
        }
    }
}

/// A caller's own TLS settings for one connection (`crate::https`): how the server's
/// certificate is checked, and what this account's owner said about older encryption. They go
/// with that connection alone.
#[derive(Clone)]
pub(crate) struct Tls {
    config: Arc<ClientConfig>,
    /// The check `config` makes of a certificate: the system's TLS is given the same one.
    #[cfg_attr(not(windows), allow(dead_code))]
    verifier: Arc<dyn ServerCertVerifier>,
    #[cfg_attr(not(windows), allow(dead_code))]
    older: OlderEncryption,
}

impl Tls {
    /// `config`, whose check of a certificate is `verifier`, for an account whose owner said `older`.
    pub(crate) fn new(config: Arc<ClientConfig>, verifier: Arc<dyn ServerCertVerifier>, older: OlderEncryption) -> Tls {
        Tls { config, verifier, older }
    }
}

/// A connection, encrypted or (to this machine, or before STARTTLS) not.
pub(crate) struct Stream<'a> {
    io: Io,
    /// Looked at before every read and write: once it is set, the connection is done for.
    cancel: Option<&'a AtomicBool>,
    /// How long a command and its answer may take, before the bytes that moved are counted in.
    patience: Duration,
    /// When the command under way was begun, and how many bytes went either way since.
    since: Instant,
    moved: u64,
    /// The last thing done was a read: the next write begins a new command.
    answered: bool,
}

impl<'a> Stream<'a> {
    fn over(io: Io) -> Stream<'a> {
        Stream { io, cancel: None, patience: COMMAND_TIMEOUT, since: Instant::now(), moved: 0, answered: false }
    }

    /// Stop at the next read or write once `cancel` is set (`None`: go on whatever happens, for
    /// a command that must not be left half done). A connection that stopped this way can't be
    /// used any more; its error says [`STOPPED`].
    pub(crate) fn watch(&mut self, cancel: Option<&'a AtomicBool>) {
        self.cancel = cancel;
    }

    /// Only a goodbye is still to be said, and it is not waited for long.
    pub(crate) fn leave(&mut self) {
        self.cancel = None;
        self.patience = FAREWELL_TIMEOUT;
        let tcp = self.io.tcp();
        let _ = tcp.set_read_timeout(Some(FAREWELL_TIMEOUT));
        let _ = tcp.set_write_timeout(Some(FAREWELL_TIMEOUT));
    }

    /// Close the connection now (both ways), so a server that counts sessions stops counting it.
    pub(crate) fn close(&mut self) {
        let _ = self.io.tcp().shutdown(std::net::Shutdown::Both);
    }

    /// Wait `io` at most for any one read or write from now on (never more than [`IO_TIMEOUT`],
    /// never for ever): for a connection kept open ([`crate::kept`]) and taken up again by a
    /// request with patience of its own.
    pub(crate) fn wait_for(&mut self, io: Duration) -> std::io::Result<()> {
        let tcp = self.io.tcp();
        let io = Some(io.min(IO_TIMEOUT).max(Duration::from_millis(1)));
        tcp.set_read_timeout(io).and_then(|()| tcp.set_write_timeout(io))
    }

    /// A connection that waits for the server to speak (IDLE, #276): a read gives up after `poll`
    /// of silence, so that its owner can look at the clock and at whether it was told to stop,
    /// and the connection is good for `patience` after the last command was sent, not for the
    /// few minutes a command and its answer are.
    pub(crate) fn wait_for_news(&mut self, poll: Duration, patience: Duration) -> std::io::Result<()> {
        self.patience = patience;
        let tcp = self.io.tcp();
        tcp.set_read_timeout(Some(poll.max(Duration::from_millis(1))))
    }

    /// The waits of an ordinary command and its answer again, after [`Stream::wait_for_news`].
    pub(crate) fn answer_normally(&mut self) -> std::io::Result<()> {
        self.patience = COMMAND_TIMEOUT;
        let tcp = self.io.tcp();
        tcp.set_read_timeout(Some(IO_TIMEOUT))
    }

    /// One read for a connection that waits for the server to speak ([`Stream::wait_for_news`]), which
    /// asks `go_on` after every read of the socket that gives up or brings no whole piece to hand over:
    /// once it says no, the read ends with [`ErrorKind::TimedOut`]. Over TLS the socket is read here,
    /// a read at a time, and rustls is given what came, so that a server that sends a record a
    /// byte at a time can't keep a read waiting past `go_on` (#2405); what came of a record is kept
    /// for the next read. Bytes come back as `read` gives them; 0 is the end of the connection.
    pub(crate) fn read_watched(&mut self, buf: &mut [u8], go_on: &mut dyn FnMut() -> bool) -> std::io::Result<usize> {
        let waited = |e: &std::io::Error| matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted);
        match &mut self.io {
            // Looked at before every read: a server that sends a byte at a time never makes a read wait.
            Io::Plain(tcp) => loop {
                if !go_on() {
                    return Err(ErrorKind::TimedOut.into());
                }
                match tcp.read(buf) {
                    Err(e) if waited(&e) => {}
                    other => return other,
                }
            },
            Io::Tls(tls) => loop {
                // What rustls already has in hand.
                match tls.conn.reader().read(buf) {
                    Ok(n) => return Ok(n),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                    Err(e) => return Err(mid_connection(e)),
                }
                if !go_on() {
                    return Err(ErrorKind::TimedOut.into());
                }
                match tls.conn.read_tls(&mut tls.sock) {
                    // The server hung up without TLS's goodbye.
                    Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
                    Ok(_) => {
                        tls.conn.process_new_packets().map_err(|e| mid_connection(std::io::Error::new(ErrorKind::InvalidData, e)))?;
                        // (An answer rustls owes the server, a key update's: sent now.)
                        while tls.conn.wants_write() {
                            tls.conn.write_tls(&mut tls.sock)?;
                        }
                    }
                    Err(e) if waited(&e) => {}
                    Err(e) => return Err(e),
                }
            },
            // Windows' own TLS reads the socket itself, as many times as a record takes: it is let
            // have one read at a time (each giving up at the socket's timeout), so that `go_on` is
            // asked between them; what came of a record stays with it for the next.
            #[cfg(windows)]
            Io::System(tls) => loop {
                if !go_on() {
                    return Err(ErrorKind::TimedOut.into());
                }
                tls.get_mut().reads_left = Some(1);
                let read = tls.read(buf);
                tls.get_mut().reads_left = None;
                match read {
                    Err(e) if waited(&e) => {}
                    other => return other,
                }
            },
        }
    }

    /// The next command begins now, however long the connection has stood ready for it.
    pub(crate) fn begin(&mut self) {
        (self.since, self.moved) = (Instant::now(), 0);
    }

    /// Have a read give up after `poll` of silence from now on, for an answer read with
    /// [`Stream::read_heard`]: writes, and the time a command has, are as they were.
    /// ([`Stream::wait_for`] puts the reads back.)
    pub(crate) fn look_every(&mut self, poll: Duration) -> std::io::Result<()> {
        let tcp = self.io.tcp();
        tcp.set_read_timeout(Some(poll.max(Duration::from_millis(1))))
    }

    /// [`Stream::read_watched`] for the answer of an ordinary command: like any other read of one it
    /// has the time the command has, and what it brings is counted in.
    pub(crate) fn read_heard(&mut self, buf: &mut [u8], go_on: &mut dyn FnMut() -> bool) -> std::io::Result<usize> {
        self.before(false)?;
        let n = self.read_watched(buf, go_on)?;
        self.moved = self.moved.saturating_add(n as u64);
        Ok(n)
    }

    /// The DER of the certificate the server showed first (its end-entity certificate), on an
    /// encrypted connection whose handshake is done: for channel binding.
    pub(crate) fn server_certificate(&self) -> Option<Vec<u8>> {
        match &self.io {
            Io::Plain(_) => None,
            Io::Tls(tls) => tls.conn.peer_certificates()?.first().map(|c| c.as_ref().to_vec()),
            #[cfg(windows)]
            Io::System(tls) => tls.peer_certificate().ok().map(|c| c.to_der().to_vec()),
        }
    }

    /// What every read and write begins with: the flag, and the time the command has had.
    fn before(&mut self, writing: bool) -> std::io::Result<()> {
        if self.cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed)) {
            return Err(std::io::Error::other(STOPPED));
        }
        if writing && self.answered {
            (self.since, self.moved) = (Instant::now(), 0);
        }
        self.answered = !writing;
        let allowed = allowed_time(self.patience, self.moved);
        if self.since.elapsed() > allowed {
            return Err(ErrorKind::TimedOut.into());
        }
        Ok(())
    }
}

impl Read for Stream<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.before(false)?;
        let n = match &mut self.io {
            Io::Plain(tcp) => tcp.read(buf),
            Io::Tls(tls) => tls.read(buf).map_err(mid_connection),
            #[cfg(windows)]
            Io::System(tls) => tls.read(buf),
        }?;
        self.moved = self.moved.saturating_add(n as u64);
        Ok(n)
    }
}

impl Write for Stream<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.before(true)?;
        let n = match &mut self.io {
            Io::Plain(tcp) => tcp.write(buf),
            Io::Tls(tls) => tls.write(buf).map_err(mid_connection),
            #[cfg(windows)]
            Io::System(tls) => tls.write(buf),
        }?;
        self.moved = self.moved.saturating_add(n as u64);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.before(true)?;
        match &mut self.io {
            Io::Plain(tcp) => tcp.flush(),
            Io::Tls(tls) => tls.flush(),
            #[cfg(windows)]
            Io::System(tls) => tls.flush(),
        }
    }
}

/// The port to connect to: the server's own, or the usual one for its security when it names none.
pub(crate) fn port(server: &Server, service: Service) -> u16 {
    match (server.port, service, server.security) {
        (0, Service::Imap, Security::Tls) => 993,
        (0, Service::Imap, _) => 143,
        (0, Service::Smtp, Security::Tls) => 465,
        (0, Service::Smtp, _) => 587,
        (0, Service::Http, Security::Tls) => 443,
        (0, Service::Http, _) => 80,
        (port, _, _) => port,
    }
}

/// The host without the brackets an IPv6 address may be written in.
fn bare(host: &str) -> &str {
    let host = host.trim();
    host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(host)
}

/// Whether `host` is this machine: `localhost`, or a loopback address (`127.0.0.1`, `::1`).
pub(crate) fn is_loopback(host: &str) -> bool {
    let host = bare(host);
    host.trim_end_matches('.').eq_ignore_ascii_case("localhost") || host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// The server's host, once it is known that connecting won't expose the password.
pub(crate) fn checked_host(server: &Server) -> Result<String, NetError> {
    let host = bare(&server.host);
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(NetError::Config(said!("the account's server has no usable name")));
    }
    if server.security == Security::None && !is_loopback(host) {
        return Err(NetError::Config(said!(
            "{host} is set to use no encryption, which would show the password to anyone on the network; choose TLS or STARTTLS",
            host
        )));
    }
    Ok(host.to_string())
}

/// Connect to `server`: encrypted from the first byte when it asks for TLS, plain otherwise (the
/// caller then does STARTTLS and [`upgrade`]s, or the server is on this machine). Also returns
/// the host, for error messages and the certificate check. It waits as `patience` says, and for
/// nothing longer than a mail server is given.
pub(crate) fn open<'a>(server: &Server, service: Service, patience: &Patience) -> Result<(Stream<'a>, String), NetError> {
    open_with(server, service, patience, None)
}

/// [`open`] with TLS settings of the caller's (`None`: the usual ones, `crate::tls`).
pub(crate) fn open_with<'a>(server: &Server, service: Service, patience: &Patience, tls: Option<Tls>) -> Result<(Stream<'a>, String), NetError> {
    open_reaching(server, service, patience, tls, Reach::Any, None)
}

/// [`open_with`], connecting only to the addresses `reach` allows.
pub(crate) fn open_reaching<'a>(
    server: &Server,
    service: Service,
    patience: &Patience,
    tls: Option<Tls>,
    reach: Reach,
    abort: Option<&AtomicBool>,
) -> Result<(Stream<'a>, String), NetError> {
    let host = checked_host(server)?;
    log::debug!("connecting to {host}:{} ({service:?}, {})", port(server, service), server.security.code());
    // One time for both, when the caller has one: the handshake gets what connecting left. Given up,
    // there is none left.
    let left = || match patience.until {
        _ if abort.is_some_and(|abort| abort.load(Ordering::Relaxed)) => Duration::ZERO,
        Some(until) => until.saturating_duration_since(Instant::now()),
        None => Duration::MAX,
    };
    let (connect, io) = (patience.connect.min(CONNECT_TIMEOUT), patience.io.min(IO_TIMEOUT));
    let tcp = dial(&host, port(server, service), server.security == Security::None, reach, connect, io, &left)?;
    let handshake = patience.handshake.min(HANDSHAKE_TIMEOUT).min(left());
    let mut stream = if server.security == Security::Tls {
        secure_expecting(tcp, &host, tls, handshake, abort, Mismatch::of(server, service))?
    } else {
        Stream::over(Io::Plain(tcp))
    };
    stream.patience = patience.command.min(COMMAND_TIMEOUT);
    Ok((stream, host))
}

/// [`open`] for a caller in more of a hurry: connecting may take `connect` at most, and one read
/// or write `io`.
pub(crate) fn open_within<'a>(server: &Server, service: Service, connect: Duration, io: Duration) -> Result<(Stream<'a>, String), NetError> {
    open(server, service, &Patience { connect, io, ..Patience::default() })
}

/// Wrap a connection in TLS after the server agreed to STARTTLS. It goes on as it was set up.
pub(crate) fn upgrade<'a>(stream: Stream<'a>, host: &str) -> Result<Stream<'a>, NetError> {
    let Stream { io, cancel, patience, .. } = stream;
    let mut secured = match io {
        Io::Plain(tcp) => secure(tcp, host, None, HANDSHAKE_TIMEOUT, None)?,
        tls @ Io::Tls(_) => Stream::over(tls),
        #[cfg(windows)]
        tls @ Io::System(_) => Stream::over(tls),
    };
    (secured.cancel, secured.patience) = (cancel, patience);
    Ok(secured)
}

/// A TCP connection with timeouts: `connect` for connecting, over all of the server's addresses,
/// and `io` for each read and write after. With `loopback_only`, whatever the name resolves to,
/// only addresses of this machine are connected to; with [`Reach::Public`], only addresses of
/// the public internet, and the very ones that were checked. `left` is the time the caller still
/// has, looked at once the name is looked up (nothing cuts that short) and before each address.
fn dial(
    host: &str,
    port: u16,
    loopback_only: bool,
    reach: Reach,
    connect: Duration,
    io: Duration,
    left: &dyn Fn() -> Duration,
) -> Result<TcpStream, NetError> {
    let failed = |reason: Text| NetError::Connect { host: host.to_string(), reason };
    let found: Vec<SocketAddr> = (host, port).to_socket_addrs().map_err(|_| failed(said!("the name couldn't be looked up")))?.collect();
    let addresses =
        allowed(found, loopback_only, reach, || nat64_answer(connect, left, || crate::pictures::system_addresses(crate::nat64::DISCOVERY_NAME, 0)))
            .map_err(failed)?;
    let tcp = connect_first(&addresses, connect, left).map_err(failed)?;
    // No time at all would mean "wait for ever".
    let io = Some(io.max(Duration::from_millis(1)));
    // Without timeouts a silent server would hang the thread: no connection then.
    let ready = tcp.set_read_timeout(io).and_then(|()| tcp.set_write_timeout(io));
    if ready.is_err() {
        return Err(failed(said!("the connection couldn't be set up")));
    }
    let _ = tcp.set_nodelay(true);
    Ok(tcp)
}

/// Those of the addresses a name has that may be connected to, or why none of them may. With
/// [`Reach::Public`], an IPv6 address is also judged by the IPv4 one it carries under a NAT64
/// prefix of the network's own ([`crate::nat64`]), which `nat64` finds the addresses of
/// `ipv4only.arpa` for; it is asked only when there is an IPv6 address to judge, and without an
/// answer no IPv6 address is connected to.
fn allowed(mut found: Vec<SocketAddr>, loopback_only: bool, reach: Reach, nat64: impl FnOnce() -> Vec<SocketAddr>) -> Result<Vec<SocketAddr>, Text> {
    if reach == Reach::Public {
        let inside = || said!("its address is on this computer or a private network");
        if !found.iter().all(|address| crate::pictures::is_public(address.ip())) {
            return Err(inside());
        }
        if found.iter().any(SocketAddr::is_ipv6) {
            let answer = nat64();
            if answer.is_empty() {
                found.retain(SocketAddr::is_ipv4);
                if found.is_empty() {
                    return Err(said!("the name couldn't be looked up"));
                }
            }
            let prefixes = crate::nat64::prefixes(&answer);
            if found.iter().any(|address| crate::nat64::reaches_inside(&prefixes, address.ip())) {
                return Err(inside());
            }
        }
    }
    Ok(found.into_iter().filter(|a| !loopback_only || a.ip().is_loopback()).take(MAX_ADDRESSES).collect())
}

/// The addresses `look` finds for [`crate::nat64::DISCOVERY_NAME`]; none when there are none, or when it
/// doesn't say within `connect` and what is `left` of the caller's time (a few seconds of it at most).
fn nat64_answer(connect: Duration, left: &dyn Fn() -> Duration, look: impl FnOnce() -> Vec<SocketAddr> + Send + 'static) -> Vec<SocketAddr> {
    let patience = connect.min(left()).min(crate::pictures::NAT64_PATIENCE);
    crate::pictures::within(patience, &crate::pictures::Cancel::new(), look).unwrap_or_default()
}

/// Connect using the bounded fallback loop shared with the deterministic regressions, within
/// `connect` and what is `left` of the caller's time; once nothing is, no other address is tried.
fn connect_first(addresses: &[SocketAddr], connect: Duration, left: &dyn Fn() -> Duration) -> Result<TcpStream, Text> {
    let started = Instant::now();
    let spent = || if left().is_zero() { Duration::MAX } else { started.elapsed() };
    connect_resolved(addresses, connect.min(left()), TcpStream::connect_timeout, spent)
}

/// A connection to the first of `addresses` that answers, all of them within `connect`, or why
/// there is none. Each address gets an equal share of the time left, so one that never answers
/// (an IPv6 address that goes nowhere, say) can't keep the next from being tried, and one that
/// fails at once hands its time on. Separated from DNS and socket setup so the bounded deadline
/// can be tested without public servers, real credentials, or wall-clock sleeps.
fn connect_resolved<T>(
    addresses: &[SocketAddr],
    connect: Duration,
    mut connector: impl FnMut(&SocketAddr, Duration) -> std::io::Result<T>,
    elapsed: impl Fn() -> Duration,
) -> Result<T, Text> {
    let mut reason = said!("no address was found for the name");
    let count = addresses.len().min(MAX_ADDRESSES);
    for (index, address) in addresses.iter().take(count).enumerate() {
        let left = connect.saturating_sub(elapsed());
        if left.is_zero() {
            reason = said!("the server didn't answer");
            break;
        }
        // One unreachable DNS result must not consume the entire connection deadline. Divide
        // the remaining budget among the remaining bounded attempts. Fast failures leave their
        // unused time for the next address; the final address gets all remaining time.
        let remaining = u32::try_from(count.saturating_sub(index)).unwrap_or(1).max(1);
        let attempt = (left / remaining).max(Duration::from_nanos(1));
        match connector(address, attempt) {
            Ok(connection) => return Ok(connection),
            Err(error) => {
                reason = match error.kind() {
                    ErrorKind::ConnectionRefused => said!("the server refused the connection"),
                    ErrorKind::TimedOut | ErrorKind::WouldBlock => said!("the server didn't answer"),
                    _ => said!("the network couldn't get there"),
                };
            }
        }
    }
    Err(reason)
}

/// The TLS settings every connection shares: the system's check of the certificate, which must
/// also match the server's name (`crate::tls`).
fn tls_config() -> Result<Arc<ClientConfig>, String> {
    crate::tls::client_config(crate::tls::Purpose::Mail)
}

/// Shake hands over `tcp`, within `handshake`, and check the server's certificate against `host`.
/// With settings of the caller's (`tls`), their check of the certificate, and the owner's answer
/// about older encryption for this connection alone.
///
/// With `abort`, the handshake is given up (an error) soon after it is set, and a wait that runs out
/// is not the end of it: only `handshake` is. (One the system's TLS makes ends by `handshake` alone;
/// none is begun once `abort` is set.)
fn secure<'a>(tcp: TcpStream, host: &str, tls: Option<Tls>, handshake: Duration, abort: Option<&AtomicBool>) -> Result<Stream<'a>, NetError> {
    secure_expecting(tcp, host, tls, handshake, abort, None)
}

/// [`secure`] for a port whose usual encryption may be another (`mismatch`): when what the server
/// says is no TLS at all, or it says nothing, the error tells what to choose. Not when it did
/// speak TLS (a certificate that isn't good, or a connection lost after its first answer).
pub(crate) fn secure_expecting<'a>(
    tcp: TcpStream,
    host: &str,
    tls: Option<Tls>,
    handshake: Duration,
    abort: Option<&AtomicBool>,
    mismatch: Option<Mismatch>,
) -> Result<Stream<'a>, NetError> {
    let failed = |reason: Text| NetError::Tls { host: host.to_string(), reason };
    let unshaken = |e: &std::io::Error, answered: bool| failed(mismatched(handshake_problem(e), mismatch.filter(|_| speaks_no_tls(e) && !answered)));
    // Shake hands now, so that a bad certificate is reported as one, and within a time limit: no
    // wait in it is longer than what is left of that, whichever TLS speaks. Afterwards the
    // connection waits as it did before (never for ever, whatever it was handed over with).
    let io = tcp.read_timeout().ok().flatten().unwrap_or(IO_TIMEOUT).min(IO_TIMEOUT);
    let deadline = Instant::now() + handshake;
    // An account whose owner agreed to its server's older encryption goes to the system's TLS, but
    // not for good: a server that has learnt better since gets the usual way back (#2934 review).
    #[cfg(windows)]
    if let Some(agreed) = tls.as_ref().filter(|own| own.older == OlderEncryption::Agreed) {
        let address = tcp.peer_addr().ok();
        let Some(address) = address.filter(|address| REFUSED.usual_way_due(address, Instant::now())) else {
            return system_tls::secure(tcp, host, agreed.verifier.clone(), deadline, io);
        };
        return match shake(tcp, host, agreed.config.clone(), deadline, io, abort, mismatch) {
            Ok(stream) => Ok(stream),
            Err(Stopped::Handshake(e, _)) if older_encryption_failure(&e) && !aborted(abort) => {
                REFUSED.note(address, Instant::now());
                let again = system_tls::reconnect(&address, deadline).ok_or_else(|| failed(handshake_problem(&e)))?;
                system_tls::secure(again, host, agreed.verifier.clone(), deadline, io)
            }
            Err(Stopped::Handshake(e, answered)) => Err(unshaken(&e, answered)),
            Err(Stopped::Failed(e)) => Err(e),
        };
    }
    // (Asked only where the owner could be: anything else stays a TLS error, and is not tried again.)
    #[cfg(windows)]
    let could_ask = tls.as_ref().filter(|own| own.older == OlderEncryption::Ask).and_then(|own| Some((tcp.peer_addr().ok()?, own.verifier.clone())));
    let config = match tls {
        Some(own) => own.config,
        // (The system's own words, as it said them.)
        None => tls_config().map_err(|e| failed(e.into()))?,
    };
    let (stopped, answered) = match shake(tcp, host, config.clone(), deadline, io, abort, mismatch) {
        Ok(stream) => return Ok(stream),
        Err(Stopped::Failed(e)) => return Err(e),
        Err(Stopped::Handshake(e, answered)) => (e, answered),
    };
    // It may be a server that offers only older encryption, which the system's TLS can still speak:
    // not used until the owner agrees (`NetError::OlderEncryption`), nor asked about for one closed
    // connection (#2934 review). The usual way is tried once more, on a connection of its own; only
    // a server that refuses that too, and then ends a handshake with the system's TLS, its certificate
    // checked, in a suite rustls leaves out, offers nothing newer. All of it within what is left of the handshake's time.
    #[cfg(windows)]
    if let Some((address, verifier)) = could_ask.filter(|_| older_encryption_failure(&stopped) && !aborted(abort))
        && let Some(again) = system_tls::reconnect(&address, deadline)
    {
        match shake(again, host, config, deadline, io, abort, mismatch) {
            Ok(stream) => return Ok(stream),
            Err(Stopped::Handshake(e, _)) if older_encryption_failure(&e) && !aborted(abort) => {
                if system_tls::offers_only_older(&address, host, verifier, deadline, io) {
                    return Err(NetError::OlderEncryption { host: host.to_string() });
                }
            }
            Err(Stopped::Handshake(e, answered)) => return Err(unshaken(&e, answered)),
            Err(Stopped::Failed(e)) => return Err(e),
        }
    }
    Err(unshaken(&stopped, answered))
}

/// `reason`, with what to choose after it when the port and the encryption chosen don't go together.
fn mismatched(reason: Text, mismatch: Option<Mismatch>) -> Text {
    match mismatch {
        Some(mismatch) => mismatch.after(reason),
        None => reason,
    }
}

/// The servers that refused the usual way for an account that may use older encryption, and when:
/// such an account tries the usual way first, and again once [`USUAL_WAY_AGAIN`] has passed. Only
/// addresses, in memory; nothing here lets a connection use older encryption.
#[cfg(any(windows, test))]
struct Refused(std::sync::Mutex<Vec<(std::net::SocketAddr, Instant)>>);

#[cfg(windows)]
static REFUSED: Refused = Refused(std::sync::Mutex::new(Vec::new()));

/// How long a server that refused the usual way isn't asked for it again.
#[cfg(any(windows, test))]
const USUAL_WAY_AGAIN: Duration = Duration::from_secs(60 * 60);

/// Most servers remembered; the oldest goes first (and is only tried once more).
#[cfg(any(windows, test))]
const MAX_REFUSED: usize = 64;

#[cfg(any(windows, test))]
impl Refused {
    fn usual_way_due(&self, address: &std::net::SocketAddr, now: Instant) -> bool {
        let kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        !kept.iter().any(|(refused, at)| refused == address && now.saturating_duration_since(*at) < USUAL_WAY_AGAIN)
    }

    fn note(&self, address: std::net::SocketAddr, now: Instant) {
        let mut kept = self.0.lock().unwrap_or_else(|e| e.into_inner());
        kept.retain(|(refused, _)| *refused != address);
        if kept.len() >= MAX_REFUSED {
            kept.remove(0);
        }
        kept.push((address, now));
    }
}

/// For a test that wants the older way at once: the server at `address` has just refused the usual one.
#[cfg(all(windows, test))]
pub(crate) fn refused_the_usual_way(address: std::net::SocketAddr) {
    REFUSED.note(address, Instant::now());
}

/// Whether nobody waits for the connection any more.
fn aborted(abort: Option<&AtomicBool>) -> bool {
    abort.is_some_and(|abort| abort.load(Ordering::Relaxed))
}

/// Why [`shake`] has no connection.
enum Stopped {
    /// The handshake itself failed, and whether the server had answered in TLS by then.
    Handshake(std::io::Error, bool),
    /// Anything else, as it is said.
    Failed(NetError),
}

/// One rustls handshake over `tcp` with `config`, by `deadline`, no read or write waiting longer
/// than `io`. Given up soon after `abort` is set; `mismatch` as for [`secure_expecting`].
fn shake<'a>(
    mut tcp: TcpStream,
    host: &str,
    config: Arc<ClientConfig>,
    deadline: Instant,
    io: Duration,
    abort: Option<&AtomicBool>,
    mismatch: Option<Mismatch>,
) -> Result<Stream<'a>, Stopped> {
    let failed = |reason: Text| Stopped::Failed(NetError::Tls { host: host.to_string(), reason });
    let name = ServerName::try_from(host.to_string()).map_err(|_| failed(said!("its name isn't one a certificate can be checked against")))?;
    let mut connection = ClientConnection::new(config, name).map_err(|e| failed(e.to_string().into()))?;
    let waits = |tcp: &TcpStream, wait: Duration| {
        let wait = Some(wait.max(Duration::from_millis(1)));
        tcp.set_read_timeout(wait).and_then(|()| tcp.set_write_timeout(wait)).map_err(|_| failed(said!("the connection couldn't be set up")))
    };
    // (Its last words too: what is still to be sent when the handshake is over.)
    while connection.is_handshaking() || connection.wants_write() {
        let left = deadline.saturating_duration_since(Instant::now());
        // (Stopped, nobody waits for the reason any more.)
        if aborted(abort) {
            return Err(failed(said!("the server took too long")));
        }
        if left.is_zero() {
            let why = said!("the server took too long");
            return Err(failed(mismatched(why, mismatch.filter(|_| !answered(&connection)))));
        }
        // (Short waits when it can be stopped, so that the flag is looked at.)
        waits(&tcp, if abort.is_some() { io.min(left).min(ABORT_LOOK) } else { io.min(left) })?;
        match handshake_step(&mut connection, &mut tcp) {
            // A signal came in between: once more, with the time that is left.
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) if abort.is_some() && matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            step => step.map_err(|e| Stopped::Handshake(e, answered(&connection)))?,
        }
    }
    waits(&tcp, io)?;
    Ok(Stream::over(Io::Tls(Box::new(StreamOwned::new(connection, tcp)))))
}

/// The cipher suite a server chose, from the first bytes it sent in a TLS 1.2 handshake: a
/// handshake record (type 22) that begins with its ServerHello (type 2). `None` for anything else,
/// an alert or a record cut short among them.
#[cfg(any(windows, test))]
fn suite_chosen(answer: &[u8]) -> Option<u16> {
    // The record's type, version and length; the message's type, its length, the version and 32
    // random octets; then the session id behind its own length, and the suite.
    if answer.first() != Some(&22) || answer.get(5) != Some(&2) {
        return None;
    }
    let session = usize::from(*answer.get(5 + 4 + 2 + 32)?);
    let at = (5 + 4 + 2 + 32 + 1usize).checked_add(session)?;
    Some(u16::from_be_bytes([*answer.get(at)?, *answer.get(at.checked_add(1)?)?]))
}

/// Whether rustls speaks the suite numbered `suite` in TLS 1.2: a server that chose it from all
/// that the system offered is no server that offers only older encryption.
#[cfg(any(windows, test))]
fn spoken_by_rustls(suite: u16) -> bool {
    rustls::crypto::ring::ALL_CIPHER_SUITES.iter().any(|known| u16::from(known.suite()) == suite)
}

/// Whether `suite`, numbered as TLS 1.2 does, encrypts with AES (CBC or GCM): the only ones an
/// owner's yes is for (#2934 review). The rest that a system may still be set to, 3DES and RC4
/// among them, is refused whatever the system allows.
#[cfg(any(windows, test))]
fn older_but_aes(suite: u16) -> bool {
    matches!(
        suite,
        // RSA, DHE_RSA and ECDHE (ECDSA, RSA) with AES-CBC and SHA-1;
        0x002f | 0x0035 | 0x0033 | 0x0039 | 0xc009 | 0xc00a | 0xc013 | 0xc014
        // the same with SHA-256 or SHA-384;
        | 0x003c | 0x003d | 0x0067 | 0x006b | 0xc023 | 0xc024 | 0xc027 | 0xc028
        // and AES-GCM.
        | 0x009c..=0x009f | 0xc02b | 0xc02c | 0xc02f | 0xc030
    )
}

/// One write or one read of a handshake, so that the time left is looked at before each: a
/// server that sends a byte now and then gets no longer than one that sends nothing.
fn handshake_step(connection: &mut ClientConnection, tcp: &mut TcpStream) -> std::io::Result<()> {
    if connection.wants_write() {
        return connection.write_tls(tcp).map(|_| ());
    }
    if connection.read_tls(tcp)? == 0 {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    connection.process_new_packets().map(|_| ()).map_err(|e| {
        // (The alert that says why, if the server still listens.)
        let _ = connection.write_tls(tcp);
        std::io::Error::new(ErrorKind::InvalidData, e)
    })
}

/// Whether a failed handshake looks like a server with no suite in common: its alert, no suite
/// at all, or a server that simply closes the connection (older Windows servers do).
#[cfg(windows)]
fn older_encryption_failure(e: &std::io::Error) -> bool {
    no_suite_in_common(e)
        || refused_handshake(e)
        || matches!(e.kind(), ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted)
}

#[cfg(windows)]
#[path = "transport_system_tls.rs"]
mod system_tls;

/// An error from the middle of an encrypted connection, with a record that failed its check said
/// in plain words; anything else as it was.
fn mid_connection(e: std::io::Error) -> std::io::Error {
    use rustls::Error;
    if matches!(e.get_ref().and_then(|inner| inner.downcast_ref::<Error>()), Some(Error::DecryptError)) {
        return std::io::Error::new(ErrorKind::InvalidData, mailcraft_proto::DamagedStream);
    }
    e
}

/// Why a handshake failed, in a few words.
fn handshake_problem(e: &std::io::Error) -> Text {
    match e.kind() {
        ErrorKind::TimedOut | ErrorKind::WouldBlock => said!("the server took too long"),
        ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted => said!("the server closed the connection"),
        // No suite in common: an old server that offers only CBC suites, which are not used here (#977).
        _ if no_suite_in_common(e) => {
            said!("the server offers only older encryption (CBC suites) that MailCraft doesn't use; its administrator can turn on the AES-GCM suites")
        }
        // The server's alert has other causes too (a version, a curve), so the suites are said as the likely one.
        _ if refused_handshake(e) => said!(
            "the server and MailCraft found no encryption in common; often the server offers only older encryption (CBC suites) that MailCraft doesn't use, and its administrator can turn on the AES-GCM suites"
        ),
        // rustls says what is wrong with the certificate or the protocol, in its own words.
        _ => Text::verbatim(e.to_string().chars().filter(|c| !c.is_control()).take(200).collect::<String>()),
    }
}

/// Whether the server has answered in TLS (its hello was taken in), whatever came of it then.
fn answered(connection: &ClientConnection) -> bool {
    connection.protocol_version().is_some()
}

/// Whether the server's side of a handshake was no TLS: silence, a closed connection, or bytes
/// that make no TLS record (the greeting of a server that begins in the clear).
fn speaks_no_tls(e: &std::io::Error) -> bool {
    use rustls::Error;
    match e.get_ref().and_then(|inner| inner.downcast_ref::<Error>()) {
        Some(e) => matches!(e, Error::InvalidMessage(_)),
        None => {
            matches!(
                e.kind(),
                ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted
            )
        }
    }
}

/// Whether the library itself found no cipher suite in common.
fn no_suite_in_common(e: &std::io::Error) -> bool {
    use rustls::{Error, PeerIncompatible};
    matches!(e.get_ref().and_then(|inner| inner.downcast_ref::<Error>()), Some(Error::PeerIncompatible(PeerIncompatible::NoCipherSuitesInCommon)))
}

/// Whether the server answered the handshake with an alert that most often means no suite in common.
fn refused_handshake(e: &std::io::Error) -> bool {
    use rustls::{AlertDescription, Error};
    matches!(
        e.get_ref().and_then(|inner| inner.downcast_ref::<Error>()),
        Some(Error::AlertReceived(AlertDescription::HandshakeFailure | AlertDescription::InsufficientSecurity))
    )
}

#[cfg(test)]
#[path = "transport_tls_error_tests.rs"]
mod tls_error_tests;

#[cfg(test)]
#[path = "transport_dial_tests.rs"]
mod dial_tests;

#[cfg(test)]
#[path = "transport_handshake_tests.rs"]
mod handshake_tests;

#[cfg(test)]
#[path = "transport_system_tls_tests.rs"]
mod system_tls_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn server(host: &str, port: u16, security: Security) -> Server {
        Server { host: host.into(), port, security }
    }

    #[test]
    fn default_ports() {
        assert_eq!(port(&server("x", 0, Security::Tls), Service::Imap), 993);
        assert_eq!(port(&server("x", 0, Security::StartTls), Service::Imap), 143);
        assert_eq!(port(&server("x", 0, Security::None), Service::Imap), 143);
        assert_eq!(port(&server("x", 0, Security::Tls), Service::Smtp), 465);
        assert_eq!(port(&server("x", 0, Security::StartTls), Service::Smtp), 587);
        assert_eq!(port(&server("x", 0, Security::None), Service::Smtp), 587);
        assert_eq!(port(&server("x", 0, Security::Tls), Service::Http), 443);
        assert_eq!(port(&server("x", 0, Security::None), Service::Http), 80);
        assert_eq!(port(&server("x", 8443, Security::Tls), Service::Http), 8443);
        assert_eq!(port(&server("x", 2525, Security::Tls), Service::Smtp), 2525);
        assert_eq!(port(&server("x", 1143, Security::None), Service::Imap), 1143);
    }

    #[test]
    fn loopback_hosts() {
        for yes in ["localhost", "LOCALHOST", "localhost.", " 127.0.0.1 ", "127.8.9.10", "::1", "[::1]"] {
            assert!(is_loopback(yes), "{yes}");
        }
        for no in [
            "",
            "mail.example.org",
            "localhost.example.org",
            "notlocalhost",
            "192.168.1.10",
            "10.0.0.1",
            "0.0.0.0",
            "::",
            "[2001:db8::1]",
            "127.0.0.1.example.org",
            "::ffff:192.0.2.1",
        ] {
            assert!(!is_loopback(no), "{no}");
        }
    }

    #[test]
    fn plain_connections_only_to_this_machine() {
        assert_eq!(checked_host(&server("127.0.0.1", 0, Security::None)).as_deref(), Ok("127.0.0.1"));
        assert_eq!(checked_host(&server("[::1]", 0, Security::None)).as_deref(), Ok("::1"));
        assert_eq!(checked_host(&server(" mail.example.org ", 0, Security::Tls)).as_deref(), Ok("mail.example.org"));
        assert_eq!(checked_host(&server("mail.example.org", 0, Security::StartTls)).as_deref(), Ok("mail.example.org"));
        for (host, security) in [
            ("mail.example.org", Security::None),
            ("192.0.2.7", Security::None),
            ("", Security::Tls),
            ("  ", Security::None),
            ("two words", Security::Tls),
        ] {
            assert!(matches!(checked_host(&server(host, 0, security)), Err(NetError::Config(_))), "{host:?}");
        }
        // Refused before any name is looked up or any socket opened.
        let Err(NetError::Config(why)) = open(&server("mail.example.org", 0, Security::None), Service::Imap, &Patience::default()) else {
            panic!("an unencrypted connection was allowed")
        };
        assert!(why.to_string().contains("mail.example.org") && why.to_string().contains("no encryption"), "{why}");
    }

    #[test]
    fn a_closed_port_is_reported_not_waited_for() {
        // A port nothing listens on.
        let (port, _held) = crate::fake::refusing_port();
        let Err(NetError::Connect { host, reason }) = open(&server("127.0.0.1", port, Security::None), Service::Smtp, &Patience::default()) else {
            panic!("connected to a closed port")
        };
        assert_eq!(host, "127.0.0.1");
        assert!(!reason.to_string().is_empty());
    }

    #[test]
    fn the_tls_settings_build() {
        assert!(tls_config().is_ok());
        // A name no certificate could be for is refused before anything is sent.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let tcp = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        assert!(matches!(secure(tcp, "not a host name", None, HANDSHAKE_TIMEOUT, None), Err(NetError::Tls { .. })));
    }

    /// A server on this machine that does with its one connection what `serve` says.
    fn serving(serve: impl FnOnce(TcpStream) + Send + 'static) -> Server {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((peer, _)) = listener.accept() {
                serve(peer);
            }
        });
        server("127.0.0.1", port, Security::None)
    }

    /// Whatever comes is sent back, for as long as the client stays.
    fn echo(mut peer: TcpStream) {
        let mut buf = [0u8; 64];
        while let Ok(n) = peer.read(&mut buf) {
            if n == 0 || peer.write_all(&buf[..n]).is_err() {
                break;
            }
        }
    }

    fn patience(io: u64, command: u64) -> Patience {
        Patience { io: Duration::from_millis(io), command: Duration::from_millis(command), ..Patience::default() }
    }

    #[test]
    fn a_silent_server_is_given_up_on() {
        // It takes the connection and never says a word.
        let (hold, held) = std::sync::mpsc::channel::<()>();
        let quiet = serving(move |peer| {
            let _ = held.recv();
            drop(peer);
        });
        let (mut stream, _) = open(&quiet, Service::Imap, &patience(200, 60_000)).unwrap();
        let started = Instant::now();
        let error = stream.read(&mut [0u8; 16]).unwrap_err();
        assert!(matches!(error.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock), "{error:?}");
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        drop(hold);
        // Nobody is given more time than a mail server gets, whatever is asked for.
        let (stream, _) =
            open(&serving(echo), Service::Imap, &Patience { io: Duration::MAX, command: Duration::MAX, ..Patience::default() }).unwrap();
        assert_eq!(stream.patience, COMMAND_TIMEOUT);
        let Io::Plain(tcp) = &stream.io else { panic!("a plain connection was asked for") };
        assert_eq!((tcp.read_timeout().unwrap(), tcp.write_timeout().unwrap()), (Some(IO_TIMEOUT), Some(IO_TIMEOUT)));
    }

    #[test]
    fn a_server_that_drips_runs_out_of_time() {
        // A byte every 20 ms: no read waits long, and the answer never ends.
        let dripping = serving(|mut peer| {
            while peer.write_all(b"x").is_ok() {
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let (mut stream, _) = open(&dripping, Service::Imap, &patience(2_000, 300)).unwrap();
        let started = Instant::now();
        let mut got = 0;
        let error = loop {
            match stream.read(&mut [0u8; 16]) {
                Ok(0) => panic!("the server went away"),
                Ok(n) => got += n,
                Err(e) => break e,
            }
        };
        assert_eq!(error.kind(), ErrorKind::TimedOut, "{error:?}");
        assert!(got > 0 && started.elapsed() < Duration::from_secs(3), "{got} bytes in {:?}", started.elapsed());
    }

    #[test]
    fn every_command_has_its_own_time_and_more_for_what_it_moves() {
        let (mut stream, _) = open(&serving(echo), Service::Imap, &patience(2_000, 150)).unwrap();
        let mut buf = [0u8; 8];
        // Three commands, each well within its time, together longer than one may take.
        for _ in 0..3 {
            stream.write_all(b"ping").unwrap();
            stream.read_exact(&mut buf[..4]).unwrap();
            std::thread::sleep(Duration::from_millis(100));
        }
        // One that is not answered in its time is given up on, however long reads may wait.
        stream.write_all(b"ping").unwrap();
        stream.read_exact(&mut buf[..4]).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(stream.read(&mut buf).unwrap_err().kind(), ErrorKind::TimedOut);
        // A second more for every kilobyte that moved: a large answer over a slow line is not
        // cut off for taking its time.
        let slow = serving(|mut peer| {
            let _ = peer.write_all(&[b'x'; 4 * 1024]);
            std::thread::sleep(Duration::from_millis(300));
            let _ = peer.write_all(b"done");
            let _ = peer.read(&mut [0u8; 1]);
        });
        let (mut stream, _) = open(&slow, Service::Imap, &patience(2_000, 150)).unwrap();
        let mut large = vec![0u8; 4 * 1024 + 4];
        stream.read_exact(&mut large).unwrap();
        assert!(large.ends_with(b"done"));
    }

    #[test]
    fn traffic_buys_a_command_only_so_much_more_time() {
        let base = Duration::from_secs(300);
        assert_eq!(allowed_time(base, 0), base);
        assert_eq!(allowed_time(base, 10 * 1024), base + Duration::from_secs(10));
        let most = base + Duration::from_secs(MAX_EXTRA_SECONDS);
        assert_eq!(allowed_time(base, u64::MAX), most);
        assert_eq!(allowed_time(base, 64 * 1024 * 1024 * 1024), most);
    }

    #[test]
    fn a_watched_connection_stops_when_it_is_told_to() {
        let cancel = AtomicBool::new(false);
        let (mut stream, _) = open(&serving(echo), Service::Imap, &Patience::default()).unwrap();
        stream.watch(Some(&cancel));
        let mut buf = [0u8; 8];
        stream.write_all(b"ping").unwrap();
        stream.read_exact(&mut buf[..4]).unwrap();
        // From the next read or write on, and it says why.
        cancel.store(true, Ordering::Relaxed);
        assert_eq!(stream.read(&mut buf).unwrap_err().to_string(), STOPPED);
        assert_eq!(stream.write(b"ping").unwrap_err().to_string(), STOPPED);
        assert_eq!(stream.flush().unwrap_err().to_string(), STOPPED);
        // Told to go on whatever happens (for what must not be left half done), it does.
        stream.watch(None);
        stream.write_all(b"ping").unwrap();
        stream.read_exact(&mut buf[..4]).unwrap();
        assert_eq!(&buf[..4], b"ping");
        // A goodbye is said whatever the flag says, and is not waited for long.
        stream.watch(Some(&cancel));
        stream.leave();
        stream.write_all(b"bye!").unwrap();
        stream.read_exact(&mut buf[..4]).unwrap();
        let Io::Plain(tcp) = &stream.io else { panic!("a plain connection was asked for") };
        assert_eq!(
            (tcp.read_timeout().unwrap(), tcp.write_timeout().unwrap(), stream.patience),
            (Some(FAREWELL_TIMEOUT), Some(FAREWELL_TIMEOUT), FAREWELL_TIMEOUT)
        );
    }

    #[test]
    fn a_server_that_is_not_speaking_tls_is_a_tls_error() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((mut peer, _)) = listener.accept() {
                let _ = peer.write_all(b"* OK plain text, not a handshake\r\n");
                let _ = peer.read(&mut [0u8; 512]);
            }
        });
        // TLS to loopback is allowed; the handshake is what fails.
        let Err(NetError::Tls { host, reason }) = open(&server("localhost", port, Security::Tls), Service::Imap, &Patience::default()) else {
            panic!("a handshake with a plain-text server succeeded")
        };
        assert_eq!(host, "localhost");
        assert!(!reason.to_string().is_empty());
    }
}

#[cfg(test)]
#[path = "transport_connect_tests.rs"]
mod connect_tests;
