// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which wait and which limit each leg of a request to an Exchange server has (#2997), against a
//! server on this machine: a whole message's answer has a minute without a byte, any other the
//! usual time in all, however the run signs in; and an answer that carries no message (one about
//! signing in, or an error) never says how large the message is. The transport's minute is no time at
//! all here, so that what waits by it ends at once and nothing in these tests waits.

use std::io::{Read, Write};
use std::net::TcpStream;

use mailcraft_ews::{Client, NtlmCredentials, Secret};

use super::*;

const WHOLE: &str = "<whole/>";

/// How the server has a run sign in, and what it says to the request once signed in.
#[derive(Clone)]
struct Server {
    ntlm: bool,
    /// The body of its answer to the first leg of an NTLM sign-in, which carries the challenge.
    challenge_body: usize,
    status: u16,
    body: Vec<u8>,
}

impl Server {
    fn basic() -> Server {
        Server { ntlm: false, challenge_body: 0, status: 200, body: WHOLE.into() }
    }

    fn ntlm() -> Server {
        Server { ntlm: true, ..Server::basic() }
    }

    /// Its address.
    fn start(self) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/EWS/Exchange.asmx", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let server = self.clone();
                std::thread::spawn(move || server.serve(stream));
            }
        });
        url
    }

    fn serve(&self, mut stream: TcpStream) {
        while let Some(authorization) = request(&mut stream) {
            let (status, challenge, body) = if authorization.is_empty() {
                (401, if self.ntlm { "NTLM".to_owned() } else { "Basic realm=\"x\"".to_owned() }, Vec::new())
            } else if self.ntlm && authorization.starts_with("NTLM TlRMTVNTUAABAAAA") {
                (401, format!("NTLM {}", mailcraft_ews::standin_ntlm::challenge_token().0), vec![b' '; self.challenge_body])
            } else {
                (self.status, String::new(), self.body.clone())
            };
            let challenge = if challenge.is_empty() { String::new() } else { format!("WWW-Authenticate: {challenge}\r\n") };
            let head = format!("HTTP/1.1 {status} X\r\n{challenge}Content-Length: {}\r\n\r\n", body.len());
            if stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(&body)).is_err() {
                return;
            }
        }
    }
}

/// Reads one request; its `Authorization` (empty for none), or `None` when the client is gone.
fn request(stream: &mut TcpStream) -> Option<String> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).ok()?;
        head.extend_from_slice(&byte);
    }
    let head = String::from_utf8_lossy(&head).into_owned();
    let field = |name: &str| {
        head.lines().filter_map(|line| line.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_owned())
    };
    let mut body = vec![0; field("Content-Length").and_then(|n| n.parse().ok()).unwrap_or(0)];
    stream.read_exact(&mut body).ok()?;
    Some(field("Authorization").unwrap_or_default())
}

fn transport(quiet: Duration) -> Transport {
    let mut transport = Transport::new("").with_ntlm(Some(NtlmCredentials::new("EXAMPLE\\ada", "an invented word").unwrap()));
    transport.quiet = quiet;
    transport
}

/// A request to `url` whose answer carries a whole message of at most `limit` bytes, or (`None`)
/// any other.
fn asking(url: &str, whole: Option<usize>) -> HttpRequest {
    let client = Client::new(url, Secret::new("Basic invented")).unwrap();
    let request = client.request(&mailcraft_ews::GetItemMime::new("AAMk").element()).unwrap();
    match whole {
        Some(limit) => request.with_larger_response_limit(limit),
        None => request,
    }
}

/// Were the two waits the other way round, the whole message would come and the other answer
/// wouldn't.
#[test]
fn only_a_whole_messages_answer_is_waited_for_by_its_silence_however_the_run_signs_in() {
    for server in [Server::basic(), Server::ntlm()] {
        let ntlm = server.ntlm;
        let url = server.start();
        let none = transport(Duration::ZERO);
        let answer = none.send(&asking(&url, None)).unwrap();
        assert_eq!((answer.status(), answer.body()), (200, WHOLE.as_bytes()), "ntlm {ntlm}: any other answer has its usual time");
        // On the connection already signed in, and on a transport of its own.
        for transport in [none, transport(Duration::ZERO)] {
            assert!(transport.send(&asking(&url, Some(1 << 20))).is_err(), "ntlm {ntlm}: no silence at all was allowed");
        }
        let answer = transport(WHOLE_MESSAGE_QUIET).send(&asking(&url, Some(1 << 20))).unwrap();
        assert_eq!((answer.status(), answer.body()), (200, WHOLE.as_bytes()), "ntlm {ntlm}");
    }
}

/// The server's challenge comes before the request is ever sent (#3003 review): one too long to be
/// read says nothing of the message.
#[test]
fn a_challenge_too_long_to_read_is_not_a_message_too_large() {
    let url = Server { challenge_body: 64 * 1024 + 1, ..Server::ntlm() }.start();
    let why = transport(WHOLE_MESSAGE_QUIET).send(&asking(&url, Some(1 << 20))).unwrap_err();
    assert_eq!(why, TransportError::Other, "{why}");
}

/// An answer that is an error carries no message, however long it is: it is told by its status.
#[test]
fn an_error_longer_than_the_message_may_be_is_told_by_its_status() {
    for server in [Server::basic(), Server::ntlm()] {
        let url = Server { status: 500, body: vec![b' '; 1_001], ..server.clone() }.start();
        let answer = transport(WHOLE_MESSAGE_QUIET).send(&asking(&url, Some(1_000))).unwrap();
        assert_eq!((answer.status(), answer.body().len()), (500, 0));
        // The message itself, past its limit, is too large.
        let url = Server { body: vec![b' '; 1_001], ..server }.start();
        let why = transport(WHOLE_MESSAGE_QUIET).send(&asking(&url, Some(1_000))).unwrap_err();
        assert_eq!(why, TransportError::BodyTooLarge);
    }
}
