// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The assistant's thread against a provider on this computer and a window played by the test.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

use mailcraft_assistant::Config;
use serde_json::json;

use super::*;

/// A provider that gives these answers in order; what it was sent comes back.
fn provider(answers: Vec<(u16, String)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}/v1", listener.local_addr().unwrap());
    let served = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for (status, body) in answers {
            let (mut stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut head, mut length) = (String::new(), 0usize);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(n) = line.to_lowercase().strip_prefix("content-length:") {
                    length = n.trim().parse().unwrap();
                }
                head.push_str(&line);
                if line.trim().is_empty() {
                    break;
                }
            }
            let mut sent = vec![0; length];
            reader.read_exact(&mut sent).unwrap();
            seen.push(head + &String::from_utf8_lossy(&sent));
            write!(
                stream,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
        seen
    });
    (base, served)
}

#[test]
fn a_spoken_request_is_written_down_and_runs_as_an_agents() {
    let call = json!({"choices": [{"message": {"role": "assistant", "tool_calls": [
        {"id": "1", "type": "function", "function": {"name": "execute", "arguments": "{\"command\":\"tasks.new\",\"params\":{\"title\":\"x\"}}"}}]}}]});
    let done = json!({"choices": [{"message": {"content": "Fait."}}]});
    let (base, served) = provider(vec![(200, json!({"text": "Ajoute une tâche"}).to_string()), (200, call.to_string()), (200, done.to_string())]);
    let config = Config { enabled: true, base, model: "m".into(), voice_model: "w".into(), language: "fr".into() };
    let (requests_tx, requests) = channel::<ControlRequest>();
    let (events_tx, events) = channel();
    // The window: it answers the one request, which says it is an agent's, allowed nothing.
    let window = std::thread::spawn(move || {
        let r = requests.recv().unwrap();
        assert_eq!(r.agent, Some(Vec::new()));
        assert_eq!((r.method.as_str(), r.params["command"].as_str()), ("engine.execute", Some("tasks.new")));
        r.reply.send(json!({"ok": true, "result": {"id": 7}})).unwrap();
    });
    let job = Job {
        to: config.with_key("secret-key"),
        said: Said::Voice(b"RIFF".to_vec()),
        context: "{}".into(),
        history: Default::default(),
        requests: requests_tx,
        events: events_tx,
        answers: channel().1,
        stop: Default::default(),
    };
    run(&job, &egui::Context::default());
    window.join().unwrap();
    let heard: Vec<Event> = events.try_iter().collect();
    assert_eq!(heard, [Event::Heard("Ajoute une tâche".into()), Event::Step("tasks.new".into()), Event::Stepped(true), Event::Reply("Fait.".into())]);
    let seen = served.join().unwrap();
    assert!(seen[0].starts_with("POST /v1/audio/transcriptions") && seen[0].contains("Bearer secret-key"), "{}", seen[0]);
    assert!(seen[1].starts_with("POST /v1/chat/completions") && !seen[1].split("\r\n\r\n").nth(1).unwrap().contains("secret-key"));
}

#[test]
fn a_key_that_would_write_a_header_is_not_sent() {
    let call = Call { method: "GET", url: "http://127.0.0.1:1/v1".into(), key: "a\r\nX: y".into(), content_type: String::new(), body: Vec::new() };
    assert_eq!(Net.send(&call).map(|a| a.status), Ok(401));
}
