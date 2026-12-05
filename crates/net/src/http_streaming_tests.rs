// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An answer that goes on for a long time, read as it comes ([`exchange_streaming`]).

use std::collections::VecDeque;
use std::io::{Read, Write};

use super::*;

/// What the fake server does next: says something, or lets a read wait out its time.
enum Step {
    Say(Vec<u8>),
    Wait,
}

struct Script {
    steps: VecDeque<Step>,
    sent: Vec<u8>,
    /// When the steps are done: wait for ever (a server that says nothing) instead of hanging up.
    quiet: bool,
}

impl Script {
    fn new(steps: Vec<Step>) -> Self {
        Self { steps: steps.into(), sent: Vec::new(), quiet: false }
    }

    /// A server that takes the request and says nothing, ever.
    fn quiet() -> Self {
        Self { steps: VecDeque::new(), sent: Vec::new(), quiet: true }
    }
}

impl Read for Script {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self.steps.pop_front() {
            Some(Step::Say(bytes)) => {
                let n = bytes.len().min(buf.len());
                buf[..n].copy_from_slice(&bytes[..n]);
                if n < bytes.len() {
                    self.steps.push_front(Step::Say(bytes[n..].to_vec()));
                }
                Ok(n)
            }
            Some(Step::Wait) => Err(std::io::ErrorKind::TimedOut.into()),
            None if self.quiet => Err(std::io::ErrorKind::TimedOut.into()),
            None => Ok(0),
        }
    }
}

impl Write for Script {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.sent.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn say(text: &str) -> Step {
    Step::Say(text.as_bytes().to_vec())
}

const HEAD_200: &str = "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nContent-Type: text/xml\r\n\r\n";

fn ask() -> Request<'static> {
    Request { method: "POST", headers: &[("Content-Type", "text/xml")], body: Some(b"<x/>"), patience: Duration::from_secs(5), max_body: 1024 }
}

fn url() -> Url {
    Url::parse("https://mail.example.org/EWS/Exchange.asmx").unwrap()
}

/// Runs a streamed exchange against `steps`: what was handed over, the answer, and how often `tick` was asked.
fn run(
    steps: Vec<Step>,
    mut tick: impl FnMut() -> bool,
    mut keep_going: impl FnMut(usize) -> bool,
) -> (Vec<String>, Result<Reply, NetError>, Vec<u8>) {
    let mut script = Script::new(steps);
    let mut pieces: Vec<String> = Vec::new();
    let result = exchange_streaming(&mut script, &url(), &ask(), Duration::from_secs(60), &mut tick, &mut |bytes: &[u8]| {
        pieces.push(String::from_utf8_lossy(bytes).into_owned());
        keep_going(pieces.len())
    });
    (pieces, result, script.sent)
}

#[test]
fn the_request_goes_out_whole_and_keeps_the_connection() {
    let (_, result, sent) = run(vec![say(&format!("{HEAD_200}0\r\n\r\n"))], || true, |_| true);
    assert_eq!(result.unwrap().status, 200);
    let sent = String::from_utf8(sent).unwrap();
    assert!(sent.starts_with("POST /EWS/Exchange.asmx HTTP/1.1\r\n"), "{sent}");
    assert!(sent.contains("Connection: keep-alive") && sent.ends_with("<x/>"), "{sent}");
}

#[test]
fn chunks_are_handed_over_as_they_arrive_with_waits_between() {
    let steps = vec![say(&format!("{HEAD_200}1\r\na\r\n")), Step::Wait, Step::Wait, say("2\r\nbc\r\n"), Step::Wait, say("0\r\n\r\n")];
    let mut ticks = 0;
    let (pieces, result, _) = run(
        steps,
        || {
            ticks += 1;
            true
        },
        |_| true,
    );
    assert_eq!(result.unwrap().status, 200);
    assert_eq!(pieces, vec!["a".to_string(), "bc".to_string()]);
    assert_eq!(ticks, 3, "each wait was looked at");
}

#[test]
fn a_chunk_cut_into_pieces_comes_whole() {
    let all = format!("{HEAD_200}5\r\nhello\r\n0\r\n\r\n");
    let steps: Vec<Step> = all.as_bytes().chunks(3).map(|piece| Step::Say(piece.to_vec())).collect();
    let (pieces, result, _) = run(steps, || true, |_| true);
    result.unwrap();
    assert_eq!(pieces, vec!["hello".to_string()]);
}

#[test]
fn the_wait_ends_when_the_caller_says_stop() {
    let steps = vec![say(&format!("{HEAD_200}1\r\na\r\n")), Step::Wait, say("1\r\nb\r\n")];
    let (pieces, result, _) = run(steps, || false, |_| true);
    assert!(result.is_err(), "a stopped wait is an error the caller knows");
    assert_eq!(pieces, vec!["a".to_string()], "what came before the stop was handed over, what would have come after was not");
}

#[test]
fn a_server_that_takes_the_request_and_says_nothing_is_given_up_on_at_the_requests_patience_not_the_streams() {
    let mut script = Script::quiet();
    let request = Request { patience: Duration::from_millis(30), ..ask() };
    // (`tick` says "go on" for ever: it is the patience of the request that ends the wait.)
    let result = exchange_streaming(&mut script, &url(), &request, Duration::from_secs(3600), &mut || true, &mut |_| true);
    assert!(is_too_slow(&result.unwrap_err()));
}

#[test]
fn the_caller_can_end_the_answer_from_what_it_hears() {
    let steps = vec![say(&format!("{HEAD_200}1\r\na\r\n1\r\nb\r\n1\r\nc\r\n0\r\n\r\n"))];
    let (pieces, result, _) = run(steps, || true, |n| n < 2);
    result.unwrap();
    assert_eq!(pieces, vec!["a".to_string(), "b".to_string()], "nothing is read past the piece that said stop");
}

#[test]
fn another_answer_is_read_whole_as_always() {
    let steps = vec![say("HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: NTLM\r\nContent-Length: 4\r\n\r\nnope")];
    let (pieces, result, _) = run(steps, || true, |_| true);
    let reply = result.unwrap();
    assert_eq!((reply.status, reply.body.as_slice(), reply.challenges.as_slice()), (401, &b"nope"[..], &["NTLM".to_string()][..]));
    assert!(pieces.is_empty());
    // A 200 that is no chunks is read whole too, within the limit of the request.
    let steps = vec![say("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")];
    let (pieces, result, _) = run(steps, || true, |_| true);
    assert_eq!(result.unwrap().body, b"ok");
    assert!(pieces.is_empty());
}

#[test]
fn a_chunk_too_large_or_a_size_that_is_no_number_is_refused() {
    let big = format!("{HEAD_200}{:x}\r\n", MAX_STREAM_CHUNK + 1);
    let (_, result, _) = run(vec![Step::Say(big.into_bytes())], || true, |_| true);
    assert!(is_too_long(&result.unwrap_err()));
    let (_, result, _) = run(vec![say(&format!("{HEAD_200}zz\r\n"))], || true, |_| true);
    assert!(matches!(result, Err(NetError::Proto(_))));
    let (_, result, _) = run(vec![say(&format!("{HEAD_200}1\r\nabX"))], || true, |_| true);
    assert!(matches!(result, Err(NetError::Proto(_))), "a chunk not followed by its line ending is garbled");
}

#[test]
fn a_connection_the_server_closes_mid_answer_is_closed() {
    let (pieces, result, _) = run(vec![say(&format!("{HEAD_200}1\r\na\r\n"))], || true, |_| true);
    assert_eq!(pieces, vec!["a".to_string()]);
    assert!(is_closed(&result.unwrap_err()));
}
