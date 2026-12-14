// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::time::Duration;

use serde_json::json;

use crate::languagetool::{Kind, check_at, read_reply};

#[test]
fn only_grammar_and_style_at_whole_character_boundaries_are_returned() {
    let issue = |kind, offset, length| {
        json!({
            "offset": offset,
            "length": length,
            "rule": {"issueType": kind},
            "message": "Agreement",
            "replacements": [{"value": "are"}, {"value": "control\u{0}character"}],
        })
    };
    let reply = json!({"matches": [
        issue("grammar", 2, 2),
        issue("style", 0, 2),
        issue("misspelling", 2, 2),
        issue("grammar", 1, 2),
        issue("grammar", 3, 0),
        issue("grammar", 4, 1),
    ]});
    let issues = read_reply(reply.to_string().as_bytes(), "🙂is").unwrap();
    assert_eq!(issues.len(), 2);
    assert_eq!((issues[0].kind, issues[0].chars.clone()), (Kind::Grammar, 1..3));
    assert_eq!(issues[0].suggestions, ["are"]);
    assert_eq!((issues[1].kind, issues[1].chars.clone()), (Kind::Style, 0..1));
}

#[test]
fn check_sends_the_draft_and_dialect_on_loopback_and_refuses_a_redirect() {
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let mut request = BufReader::new(stream);
        let mut start = String::new();
        request.read_line(&mut start).unwrap();
        assert_eq!(start, "POST /v2/check HTTP/1.1\r\n");
        let mut length = 0;
        loop {
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            if line.trim().is_empty() {
                break;
            }
            let (name, value) = line.split_once(':').unwrap();
            assert!(!name.eq_ignore_ascii_case("authorization"));
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse::<usize>().unwrap();
            }
        }
        let mut body = vec![0; length];
        request.read_exact(&mut body).unwrap();
        assert_eq!(
            crate::http::pairs(&String::from_utf8(body).unwrap()),
            [("language".into(), "en-GB".into()), ("text".into(), "We is here.".into())]
        );
        request
            .get_mut()
            .write_all(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/v2/check\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .unwrap();
    });
    let error = check_at(port, "en-GB", "We is here.").unwrap_err();
    assert!(matches!(error, crate::NetError::Config(_)));
    server.join().unwrap();
}
