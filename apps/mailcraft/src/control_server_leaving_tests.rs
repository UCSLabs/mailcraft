// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A client that goes while its request waits is noticed, and one that has only sent all it had
//! to say still gets its answer.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use mailcraft_ui_egui::ControlRequest;
use serde_json::{Value, json};

use super::{FIRST_REQUEST, serve_on};

const KEY: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

/// A client that has asked something, and the request as the window has it.
fn asked() -> (TcpStream, Receiver<ControlRequest>, ControlRequest) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let rx = serve_on(listener, egui::Context::default(), KEY.to_string(), FIRST_REQUEST, false);
    let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
    writeln!(client, r#"{{"id":1,"key":"{KEY}","method":"mail.list"}}"#).unwrap();
    let request = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    (client, rx, request)
}

#[test]
fn a_client_that_has_gone_is_noticed_while_its_request_waits() {
    let (client, _rx, request) = asked();
    assert!(!request.asker.gone());
    drop(client);
    for _ in 0..600 {
        if request.asker.gone() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("nobody noticed");
}

/// Also when it had sent more meanwhile, which nobody has read yet.
#[test]
fn a_client_that_sent_more_and_went_is_noticed() {
    let (mut client, _rx, request) = asked();
    writeln!(client, r#"{{"id":2,"key":"{KEY}","method":"app.status"}}"#).unwrap();
    std::thread::sleep(super::LOOK_EVERY * 2);
    assert!(!request.asker.gone());
    drop(client);
    for _ in 0..200 {
        if request.asker.gone() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("nobody noticed");
}

/// Also when what it had sent is a line as long as one may be.
#[test]
fn a_client_that_sent_the_longest_line_and_went_is_noticed() {
    for more in 0..=1 {
        let (mut client, _rx, request) = asked();
        let start = format!(r#"{{"id":2,"key":"{KEY}","method":"app.status","pad":""#);
        let pad = "x".repeat(super::MAX_LINE - start.len() - 3 + more);
        let line = format!("{start}{pad}\"}}\n");
        assert_eq!(line.len(), super::MAX_LINE + more);
        client.write_all(line.as_bytes()).unwrap();
        drop(client);
        let noticed = (0..200).any(|_| {
            std::thread::sleep(Duration::from_millis(50));
            request.asker.gone()
        });
        assert!(noticed, "{more} over");
    }
}

/// What it sent meanwhile is run in its turn, whole, when it only closed its side then.
#[test]
fn a_client_that_sent_more_and_closed_its_side_is_answered_to_all_of_it() {
    let (mut client, rx, request) = asked();
    let long = "x".repeat(200_000);
    writeln!(client, r#"{{"id":2,"key":"{KEY}","method":"mail.list","params":{{"query":"{long}"}}}}"#).unwrap();
    writeln!(client, r#"{{"id":3,"key":"{KEY}","method":"app.status"}}"#).unwrap();
    client.shutdown(Shutdown::Write).unwrap();
    std::thread::sleep(super::LOOK_EVERY * 6);
    assert!(!request.asker.gone(), "it still reads");
    request.reply.send(json!({"ok": true})).unwrap();
    let second = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!((second.method.as_str(), second.params["query"].as_str()), ("mail.list", Some(long.as_str())));
    second.reply.send(json!({"ok": true})).unwrap();
    let third = rx.recv_timeout(Duration::from_secs(30)).unwrap();
    assert_eq!(third.method, "app.status");
    third.reply.send(json!({"ok": true})).unwrap();
    let mut said = String::new();
    client.read_to_string(&mut said).unwrap();
    let ids: Vec<Value> = said.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["id"].clone()).collect();
    assert_eq!(ids, [1, 2, 3]);
}

#[test]
fn a_client_that_only_closed_its_side_is_answered() {
    let (mut client, _rx, request) = asked();
    client.shutdown(Shutdown::Write).unwrap();
    // Longer than it takes to look whether it has gone, more than once.
    std::thread::sleep(super::LOOK_EVERY * 9);
    assert!(!request.asker.gone(), "it still reads");
    request.reply.send(json!({"ok": true, "result": 7})).unwrap();
    let mut said = String::new();
    client.read_to_string(&mut said).unwrap();
    assert_eq!(said.lines().count(), 1, "{said:?}");
    let spaces = said.len() - said.trim_start().len();
    assert!((1..=4).contains(&spaces), "about one a second: {spaces}");
    assert_eq!(serde_json::from_str::<Value>(&said).unwrap(), json!({"id": 1, "ok": true, "result": 7}));
}

#[test]
fn a_client_that_keeps_its_side_open_is_sent_its_answer_alone() {
    let (client, _rx, request) = asked();
    std::thread::sleep(super::LOOK_EVERY * 5);
    assert!(!request.asker.gone());
    request.reply.send(json!({"ok": true, "result": 7})).unwrap();
    let mut said = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(client), &mut said).unwrap();
    assert!(said.starts_with('{'), "{said:?}");
}
