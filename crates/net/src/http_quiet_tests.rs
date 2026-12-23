// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An answer waited for while it comes ([`Waits::Quiet`]), as a message downloaded whole is: it may
//! take as long as it takes, so long as it doesn't go a while without a byte. The clock is the
//! test's own, moved on by the fake server: nothing here sleeps.

use std::cell::Cell;
use std::collections::VecDeque;
use std::io::Read;

use super::*;

thread_local! {
    static NOW: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// The test's time: it begins at the first look, and moves only when the server waits.
fn clock() -> Instant {
    NOW.with(|now| {
        let at = now.get().unwrap_or_else(Instant::now);
        now.set(Some(at));
        at
    })
}

fn pass(time: Duration) {
    let at = clock();
    NOW.with(|now| now.set(at.checked_add(time)));
}

/// A server that sends each piece after waiting as long as it says.
struct Slow(VecDeque<(Duration, Vec<u8>)>);

impl Read for Slow {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let Some((wait, piece)) = self.0.front_mut() else { return Ok(0) };
        pass(std::mem::take(wait));
        let n = piece.len().min(buf.len());
        buf[..n].copy_from_slice(&piece[..n]);
        piece.drain(..n);
        if piece.is_empty() {
            self.0.pop_front();
        }
        Ok(n)
    }
}

/// An answer of `pieces` pieces of a kilobyte, each `apart` after the one before.
fn slow_answer(pieces: usize, apart: Duration) -> Slow {
    let mut steps = VecDeque::new();
    steps.push_back((Duration::ZERO, format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", pieces * 1024).into_bytes()));
    for n in 0..pieces {
        steps.push_back((apart, vec![b'a' + (n % 26) as u8; 1024]));
    }
    Slow(steps)
}

fn read(server: &mut Slow, waits: Waits) -> Result<Reply, NetError> {
    let started = clock();
    read_reply_waiting(server, started, Duration::from_secs(30), MAX_LARGE_BODY, waits, clock).map(|(reply, _)| reply)
}

#[test]
fn a_slow_steady_answer_comes_whole_however_long_it_takes() {
    // 200 pieces, each 59 seconds after the last: more than three hours in all.
    let started = clock();
    let reply = read(&mut slow_answer(200, Duration::from_secs(59)), Waits::Quiet(Duration::from_secs(60))).unwrap();
    assert_eq!(reply.body.len(), 200 * 1024);
    assert!(clock().duration_since(started) > Duration::from_secs(3 * 3600));
    // Waited for in all, as any other answer is, it is given up on.
    let error = read(&mut slow_answer(200, Duration::from_secs(59)), Waits::Total).unwrap_err();
    assert!(is_too_slow(&error), "{error}");
}

#[test]
fn an_answer_that_stalls_is_given_up_on() {
    // Quick, then a minute and a second of nothing in the middle.
    let mut server = slow_answer(10, Duration::from_secs(1));
    server.0[5].0 = Duration::from_secs(61);
    let error = read(&mut server, Waits::Quiet(Duration::from_secs(60))).unwrap_err();
    assert!(is_too_slow(&error), "{error}");
    // A minute less a second is no stall.
    let mut server = slow_answer(10, Duration::from_secs(1));
    server.0[5].0 = Duration::from_secs(59);
    assert_eq!(read(&mut server, Waits::Quiet(Duration::from_secs(60))).unwrap().body.len(), 10 * 1024);
}

#[test]
fn a_body_of_a_known_length_is_handed_out_as_it_was_read() {
    // Its room taken once, for its length: never grown to twice it, and not copied at the end.
    let reply = read(&mut slow_answer(3000, Duration::ZERO), Waits::Total).unwrap();
    assert_eq!(reply.body.len(), 3000 * 1024);
    assert!(reply.body.capacity() <= reply.body.len() + 2 * READ_CHUNK, "{} for {}", reply.body.capacity(), reply.body.len());
}

#[test]
fn a_connection_given_no_cap_still_wants_a_kilobyte_a_second() {
    let five_minutes = Duration::from_secs(300);
    // 400 MiB moved: far past the half hour the bytes may add, without the cap.
    let moved = 400u64 << 20;
    assert!(transport::allowed_time_uncapped(five_minutes, moved) > Duration::from_secs(400 * 1024));
    assert_eq!(transport::allowed_time_uncapped(five_minutes, 0), five_minutes);
}

#[test]
fn silence_is_counted_from_the_last_octets_that_came() {
    // The one measure the reader and an event stream (#2405) both wait by.
    let mut silence = Silence::from(clock(), Duration::from_secs(60), clock);
    pass(Duration::from_secs(59));
    assert!(!silence.over());
    silence.heard();
    pass(Duration::from_secs(59));
    assert!(!silence.over(), "counted from the start, not from what came");
    pass(Duration::from_secs(1));
    assert!(silence.over());
}

#[test]
fn a_body_that_runs_to_the_end_of_the_connection_is_handed_over_not_copied() {
    // (No length and no chunks: read until the server hangs up.) Once handed out, the reader
    // holds none of it: the body is held once, not twice over.
    let body = vec![b'x'; 3 << 20];
    let mut stream = std::io::Cursor::new(body.clone());
    let mut reader = Reader::new(&mut stream, clock(), Duration::from_secs(30), Waits::Total, clock);
    let out = reader.rest(MAX_LARGE_BODY).unwrap();
    assert_eq!(out, body);
    assert_eq!(reader.buf.capacity(), 0, "the reader kept {} bytes of room", reader.buf.capacity());
}

/// #3003 review: an answer there isn't the memory for is not an answer too long, whose message
/// would count as too large from then on: it is an error of its own, however its end is told.
#[test]
fn an_answer_there_is_no_memory_for_is_not_too_long() {
    let body = "x".repeat(300_000);
    for head in [
        format!("Content-Length: {}\r\n\r\n{body}", body.len()),
        format!("\r\n{body}"),
        format!("Transfer-Encoding: chunked\r\n\r\n{:x}\r\n{body}\r\n0\r\n\r\n", body.len()),
    ] {
        let answer = format!("HTTP/1.1 200 OK\r\n{head}");
        let read = || read_reply(&mut answer.as_bytes(), Instant::now(), Duration::from_secs(30), MAX_LARGE_BODY);
        assert_eq!(read().unwrap().body.len(), body.len());
        let error = with_memory_for(200_000, read).unwrap_err();
        assert!(is_out_of_memory(&error) && !is_too_long(&error) && !error.is_unreachable(), "{error}");
    }
    // One that is too long is that still.
    let error = read_reply(&mut "HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n".as_bytes(), Instant::now(), Duration::from_secs(30), 10).unwrap_err();
    assert!(is_too_long(&error) && !is_out_of_memory(&error), "{error}");
}

#[test]
fn an_answer_in_chunks_is_given_no_more_room_than_it_may_have() {
    let chunk = format!("{:x}\r\n{}\r\n", 1000, "x".repeat(1000));
    let answer = format!("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n{}0\r\n\r\n", chunk.repeat(150));
    let reply = read_reply(&mut answer.as_bytes(), Instant::now(), Duration::from_secs(30), 150_000).unwrap();
    assert_eq!((reply.body.len(), reply.body.capacity()), (150_000, 150_000));
}
