// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Naming a server that receives an account's mail (#2198): the command, the agent's question,
//! and mail as it is read from its bytes, the way a server hands it over.

use mailcraft_model::auth_results::vouched;
use mailcraft_model::{Id, Message};
use serde_json::{Value, json};

use crate::Session;

const NAMED: &str = "filter.gateway.example";

fn session() -> (Session, Id) {
    let mut s = Session::empty();
    let id = s
        .run(
            "account.add",
            &json!({"email": "ada@mail.example", "incoming": {"host": "imap.mail.example"}, "outgoing": {"host": "smtp.mail.example"}}),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    (s, id)
}

fn set(s: &mut Session, id: Id, servers: Value) -> Result<Value, String> {
    s.run("account.setTrustedServers", &json!({"id": id, "servers": servers})).map_err(|e| e.to_string())
}

/// The mail as the reporter's arrives: the filter writes one header per check, SPF on top.
fn delivered() -> Message {
    let mut m = mailcraft_mime_model::parse_fetched(RAW.as_bytes());
    m.uid = 7;
    m
}

const RAW: &str = "Received: from filter.gateway.example (relay.gateway.example [192.0.2.7]) by smtp.mail.example (Postfix) with ESMTPS id 1; Tue, 1 Dec 2026 10:00:02 +0000\r\n\
Authentication-Results: filter.gateway.example; spf=pass smtp.mailfrom=sender.example\r\n\
Authentication-Results: filter.gateway.example; dmarc=pass header.from=sender.example\r\n\
Authentication-Results: filter.gateway.example; dkim=pass header.d=sender.example\r\n\
Authentication-Results: mx.mail.example; dmarc=pass header.from=sender.example\r\n\
X-Spam-Status: No\r\n\
Received: from out.sender.example (out.sender.example [198.51.100.9]) by filter.gateway.example (Postfix) with ESMTPS id 2; Tue, 1 Dec 2026 10:00:01 +0000\r\n\
From: Sender <news@sender.example>\r\nSubject: News\r\n\r\nHello\r\n";

#[test]
fn naming_the_filter_has_its_verdict_believed() {
    let (mut s, id) = session();
    let m = delivered();
    assert!(!vouched(s.mailbox.account(id), &m));
    let shown = set(&mut s, id, json!(["Filter.Gateway.Example."])).unwrap();
    assert_eq!(shown["servers"], json!([NAMED]));
    assert!(vouched(s.mailbox.account(id), &m));
    set(&mut s, id, json!([])).unwrap();
    assert!(!vouched(s.mailbox.account(id), &m));
}

#[test]
fn mail_stored_before_is_placed_by_the_hops_once_it_is_fetched_again() {
    let (mut s, id) = session();
    set(&mut s, id, json!([NAMED])).unwrap();
    let folder = s.mailbox.folder_of_kind(id, mailcraft_model::FolderKind::Inbox).unwrap();
    let here = s.mailbox.add_message(Message { id: 0, folder, results_hop_kept: false, ..delivered() }).unwrap();
    assert!(!vouched(s.mailbox.account(id), s.mailbox.message(here).unwrap()));
    assert_eq!(crate::cmd::graph_down::take_mime(&mut s.mailbox, here, id, RAW.as_bytes(), false), Some(true));
    assert!(vouched(s.mailbox.account(id), s.mailbox.message(here).unwrap()));
}

#[test]
fn junk_is_refused_and_leaves_the_list_as_it_was() {
    let (mut s, id) = session();
    set(&mut s, id, json!([NAMED])).unwrap();
    for bad in [
        json!(["ada@gateway.example"]),
        json!([5]),
        json!("x.example"),
        json!(["a.example", "b.example", "c.example", "d.example", "e.example", "f.example"]),
    ] {
        assert!(set(&mut s, id, bad.clone()).is_err(), "{bad}");
    }
    assert!(set(&mut s, id, json!(vec!["a.example"; 100])).is_err());
    // An entry past the field cap is refused for its length, before it is read as a name.
    let too_long = "a".repeat(1_001);
    assert!(set(&mut s, id, json!([too_long])).unwrap_err().contains("too long"));
    assert_eq!(s.run("account.trustedServers", &json!({"id": id})).unwrap()["servers"], json!([NAMED]));
}

#[test]
fn a_microsoft_account_takes_none() {
    let mut s = Session::empty();
    let id = s.run("account.add", &json!({"email": "ada@contoso.example", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    assert!(set(&mut s, id, json!([NAMED])).unwrap_err().contains("Microsoft"));
    assert_eq!(s.run("account.trustedServers", &json!({"id": id})).unwrap()["takes"], false);
    set(&mut s, id, json!([])).unwrap();
}

#[test]
fn an_agent_is_asked_before_it_names_a_server_and_told_which() {
    let (s, id) = session();
    let long = format!("{}.gateway.example", "a".repeat(60));
    let params = json!({"id": id, "servers": [NAMED, long]});
    let verdict = crate::agent::check(&s, "account.setTrustedServers", &params, &[]);
    assert!(matches!(verdict, crate::agent::Verdict::Ask(..)), "{verdict:?}");
    assert_eq!(crate::agent::check(&s, "account.trustedServers", &json!({"id": id}), &[]), crate::agent::Verdict::Run);
    let said = crate::agent::describe(&s, "account.setTrustedServers", &params);
    assert!(said.contains(NAMED) && said.contains(&long) && said.contains("ada@mail.example"), "{said}");
    let none = crate::agent::describe(&s, "account.setTrustedServers", &json!({"id": id, "servers": []}));
    assert!(none.contains("none"), "{none}");
}

/// The question for `servers`, and what the command then keeps.
fn asked_and_stored(servers: Value) -> (String, Result<Value, String>) {
    let (mut s, id) = session();
    let said = crate::agent::describe(&s, "account.setTrustedServers", &json!({"id": id, "servers": servers}));
    let stored = set(&mut s, id, servers).map(|shown| shown["servers"].clone());
    (said, stored)
}

#[test]
fn an_entry_too_long_is_refused() {
    let (said, stored) = asked_and_stored(json!(["a".repeat(1_001)]));
    assert!(stored.is_err(), "{stored:?}");
    assert!(said.contains("refuse"), "{said}");
}

#[test]
fn the_question_names_what_would_be_stored() {
    let (said, stored) = asked_and_stored(json!([" Filter.Gateway.Example. ", "filter.gateway.example"]));
    assert_eq!(stored, Ok(json!([NAMED])));
    assert!(said.contains(&format!("with: {NAMED}. ")), "{said}");
    let (said, stored) = asked_and_stored(json!([""]));
    assert_eq!(stored, Ok(json!([])));
    assert!(said.contains("with none"), "{said}");
}

#[test]
fn mail_whose_header_was_not_kept_whole_is_not_placed() {
    let (mut s, id) = session();
    set(&mut s, id, json!([NAMED])).unwrap();
    let after_the_hop = |lines: usize| {
        let folded = format!(" {}\r\n", "a".repeat(990)).repeat(lines);
        let raw = format!(
            "Received: from filter.gateway.example by smtp.mail.example with ESMTPS id 1\r\n\
Received: from out.sender.example by filter.gateway.example with ESMTPS id 2\r\n{folded}\
Authentication-Results: filter.gateway.example; dmarc=pass header.from=sender.example\r\n\
Received: from mail.sender.example by filter.gateway.example with ESMTPS id 3\r\n\
From: Sender <news@sender.example>\r\nSubject: News\r\n\r\nHello\r\n"
        );
        let mut m = mailcraft_mime_model::parse_fetched(raw.as_bytes());
        m.uid = 7;
        m
    };
    for lines in [0, 3, 60, 70, 300] {
        assert!(!vouched(s.mailbox.account(id), &after_the_hop(lines)), "{lines}");
    }
    assert!(!after_the_hop(70).results_hop_kept);
}
