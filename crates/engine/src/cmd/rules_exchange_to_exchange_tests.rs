// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A rule of one Exchange server account that moves mail into a folder of another Exchange server
//! account (two mailboxes, two servers): what is made on each server, and what is never asked of
//! the wrong one.

use mailcraft_model::sync::{
    EwsFolderDeltas, EwsMailResult, EwsMessagePage, GraphFetchResult, GraphFetched, GraphFolder, GraphMessage, ServerMessage,
};
use mailcraft_model::{Address, FolderKind, Id, Queued};
use serde_json::json;

use crate::Session;
use crate::cmd::{ews_mail, graph_up};

const URL_A: &str = "https://exchange.a.example/EWS/Exchange.asmx";
const URL_B: &str = "https://exchange.b.example/EWS/Exchange.asmx";

/// An Exchange server account with its Inbox read (`inbox` is the server's id of it): the account
/// and its Inbox here.
fn exchange(s: &mut Session, email: &str, url: &str, inbox: &str) -> (Id, Id) {
    let account = s.run("account.add", &json!({"email": email, "kind": "exchange", "ews": {"url": url}})).unwrap()["id"].as_u64().unwrap();
    let piece = || EwsMailResult { account, email: email.into(), url: url.into(), partial: true, ..Default::default() };
    let folders = vec![GraphFolder { id: inbox.into(), name: "Inbox".into(), kind: FolderKind::Inbox, ..Default::default() }];
    let deltas = EwsFolderDeltas { changed: folders, afresh: true, ..Default::default() };
    ews_mail::apply_ews_mail(s, EwsMailResult { folders: Some(deltas), hierarchy: "HIER-1".into(), ..piece() }).unwrap();
    let first = EwsMessagePage { folder: inbox.into(), afresh: true, last: true, state: "S-1".into(), ..Default::default() };
    ews_mail::apply_ews_mail(s, EwsMailResult { pages: vec![first], ..piece() }).unwrap();
    ews_mail::apply_ews_mail(s, EwsMailResult { whole: true, partial: false, ..piece() }).unwrap();
    (account, s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap())
}

/// A rule list like that of an Exchange account that files its alert mail into another account's
/// folders (rules on the recipient, on the text, on the sender, some that stop): mail "to
/// alerts@" that arrives listed without its recipients (Exchange 2010) and is then fetched is
/// moved by the second rule that can tell, as one rule alone would.
#[test]
fn a_list_of_rules_moves_listed_mail_into_the_other_account_once_it_is_fetched() {
    let mut s = Session::empty();
    let (a, a_inbox) = exchange(&mut s, "ada@a.example", URL_A, "A-IN");
    let (b, b_inbox) = exchange(&mut s, "ada@b.example", URL_B, "B-IN");
    let rule = |name: &str, conditions: serde_json::Value, stop: bool| {
        json!({"name": name, "account": a, "server": false, "stop": stop, "conditions": conditions,
            "actions": [{"type": "moveTo", "value": b_inbox}, {"type": "markRead"}]})
    };
    let rules = [
        rule("Sender one", json!([{"type": "fromContains", "value": "SENDER-ONE-0001"}, {"type": "toContains", "value": "ALERTS"}]), true),
        rule("Log", json!([{"type": "toContains", "value": ["log", "log@"]}]), false),
        rule("Alerts", json!([{"type": "toContains", "value": ["alerts", "alerts@"]}]), true),
        rule("Nightly", json!([{"type": "bodyContains", "value": "The nightly job"}]), false),
        rule("Jobs", json!([{"type": "bodyContains", "value": ["Task run:", "Sync run:", "Copy run:"]}]), false),
        rule("Admin", json!([{"type": "fromContains", "value": "admin@sender.example"}]), true),
    ];
    for r in &rules {
        s.run("rules.add", r).unwrap();
    }
    let listed = GraphMessage {
        server: ServerMessage { id: "A-N1".into(), folder: "A-IN".into(), size: 1_200, change_key: "CK1".into(), ..Default::default() },
        message_id: "N1@example.org".into(),
        subject: "Server: critical event".into(),
        from: Address::new("Monitor", "monitor@sender.example"),
        sent: 1_000,
        received: 1_060,
        cut: true,
        ..Default::default()
    };
    let delta =
        EwsMessagePage { folder: "A-IN".into(), messages: vec![listed], last: true, from: "S-1".into(), state: "S-2".into(), ..Default::default() };
    let piece = || EwsMailResult { account: a, email: "ada@a.example".into(), url: URL_A.into(), partial: true, ..Default::default() };
    ews_mail::apply_ews_mail(&mut s, EwsMailResult { pages: vec![delta], ..piece() }).unwrap();
    assert_eq!(s.mailbox.messages.values().find(|m| m.server.as_ref().is_some_and(|x| x.id == "A-N1")).unwrap().folder, a_inbox);

    let mime = "From: Monitor <monitor@sender.example>\r\nTo: alerts@example.org\r\nSubject: Server: critical event\r\nMessage-ID: <N1@example.org>\r\n\r\nA service was stopped.\r\n";
    let fetched = vec![GraphFetched { id: "A-N1".into(), mime: mime.as_bytes().to_vec() }];
    ews_mail::apply_ews_fetch(&mut s, GraphFetchResult { account: a, email: "ada@a.example".into(), fetched, ..Default::default() }).unwrap();

    let m = s.mailbox.messages.values().find(|m| m.subject.starts_with("Server:")).unwrap();
    assert_eq!((m.account, m.folder), (b, b_inbox), "moved into the other account; read: {}, folder {}", m.read, m.folder);
}

/// An Exchange 2010 server gives the recipients of a message one by one as it lists it: the rule
/// on the recipient then applies as the mail arrives, before its text is here. A move into another
/// account is made of the whole message there, but the owner doesn't wait for the download to see
/// it moved: it lies there at once, not refused ("isn't downloaded yet") and forgotten with the mail
/// read and left in the Inbox for good.
#[test]
fn mail_listed_with_its_recipients_but_not_its_text_is_moved_into_the_other_account_at_once() {
    let mut s = Session::empty();
    let (a, a_inbox) = exchange(&mut s, "ada@a.example", URL_A, "A-IN");
    let (b, b_inbox) = exchange(&mut s, "ada@b.example", URL_B, "B-IN");
    let rule = json!({"name": "Alerts", "account": a, "server": false, "stop": true,
        "conditions": [{"type": "toContains", "value": ["alerts", "alerts@"]}],
        "actions": [{"type": "moveTo", "value": b_inbox}, {"type": "markRead"}]});
    s.run("rules.add", &rule).unwrap();
    let listed = GraphMessage {
        server: ServerMessage { id: "A-N1".into(), folder: "A-IN".into(), size: 1_200, change_key: "CK1".into(), ..Default::default() },
        message_id: "N1@example.org".into(),
        subject: "Critical event".into(),
        from: Address::new("Monitor", "monitor@sender.example"),
        to: vec![Address::new("", "alerts@example.org")],
        sent: 1_000,
        received: 1_060,
        ..Default::default()
    };
    let delta =
        EwsMessagePage { folder: "A-IN".into(), messages: vec![listed], last: true, from: "S-1".into(), state: "S-2".into(), ..Default::default() };
    let piece = || EwsMailResult { account: a, email: "ada@a.example".into(), url: URL_A.into(), partial: true, ..Default::default() };
    ews_mail::apply_ews_mail(&mut s, EwsMailResult { pages: vec![delta], ..piece() }).unwrap();
    let m = s.mailbox.messages.values().find(|m| m.subject == "Critical event").unwrap();
    assert_eq!((m.account, m.folder), (b, b_inbox), "moved as it is listed");
    assert!(m.read && m.unfetched && m.moving_out.as_ref().is_some_and(|out| out.account == a && out.id == "A-N1"));
    assert_eq!(s.mailbox.messages_in(a_inbox).count(), 0);

    let mime = "From: Monitor <monitor@sender.example>\r\nTo: alerts@example.org\r\nSubject: Critical event\r\nMessage-ID: <N1@example.org>\r\n\r\nA service was stopped.\r\n";
    let fetched = vec![GraphFetched { id: "A-N1".into(), mime: mime.as_bytes().to_vec() }];
    ews_mail::apply_ews_fetch(&mut s, GraphFetchResult { account: a, email: "ada@a.example".into(), fetched, ..Default::default() }).unwrap();
    let m = s.mailbox.messages.values().find(|m| m.subject == "Critical event").unwrap();
    assert!(m.account == b && m.folder == b_inbox && !m.unfetched && m.body.text.contains("A service was stopped."), "whole where it lies");
}

/// The mail of "A" arrives listed, without its recipients (as an Exchange 2010 server lists it);
/// a rule of A's moves what is "to log" into B's Inbox; it is fetched whole.
#[test]
fn mail_a_rule_moves_from_one_exchange_account_into_another_is_made_on_the_other_server_not_moved_there() {
    let mut s = Session::empty();
    let (a, a_inbox) = exchange(&mut s, "ada@a.example", URL_A, "A-IN");
    let (b, b_inbox) = exchange(&mut s, "ada@b.example", URL_B, "B-IN");
    let rule = json!({"name": "To log", "account": a, "server": false,
        "conditions": [{"type": "toContains", "value": ["log", "log@"]}], "actions": [{"type": "moveTo", "value": b_inbox}]});
    s.run("rules.add", &rule).unwrap();

    let unanswered = GraphMessage {
        server: ServerMessage { id: "A-N1".into(), folder: "A-IN".into(), size: 1_200, change_key: "CK1".into(), ..Default::default() },
        message_id: "N1@example.org".into(),
        subject: "Backup job".into(),
        from: Address::new("Zoe", "zoe@example.org"),
        sent: 1_000,
        received: 1_060,
        cut: true,
        ..Default::default()
    };
    let delta = EwsMessagePage {
        folder: "A-IN".into(),
        messages: vec![unanswered],
        last: true,
        from: "S-1".into(),
        state: "S-2".into(),
        ..Default::default()
    };
    let piece = || EwsMailResult { account: a, email: "ada@a.example".into(), url: URL_A.into(), partial: true, ..Default::default() };
    ews_mail::apply_ews_mail(&mut s, EwsMailResult { pages: vec![delta], ..piece() }).unwrap();
    assert_eq!(
        s.mailbox.messages.values().find(|m| m.subject == "Backup job").unwrap().folder,
        a_inbox,
        "recipients unknown as it arrives: it stays"
    );

    let mime = "From: Zoe <zoe@example.org>\r\nTo: log@example.org\r\nSubject: Backup job\r\nMessage-ID: <N1@example.org>\r\n\r\nBackup job: ok.\r\n";
    let fetched = vec![GraphFetched { id: "A-N1".into(), mime: mime.as_bytes().to_vec() }];
    ews_mail::apply_ews_fetch(&mut s, GraphFetchResult { account: a, email: "ada@a.example".into(), fetched, ..Default::default() }).unwrap();

    let m = s.mailbox.messages.values().find(|m| m.subject == "Backup job").unwrap();
    assert_eq!((m.account, m.folder), (b, b_inbox), "it lies in B's Inbox now");
    // B's server never heard of A's id: it is to be made there from the whole message, and A's copy goes after.
    assert!(m.server.is_none(), "B has no server id of it: {:?}", m.server);
    assert!(s.mailbox.queued.iter().any(|q| matches!(q, Queued::PlaceMessage { account, message, .. } if *account == b && *message == m.id)));
    assert!(m.moving_out.as_ref().is_some_and(|out| out.account == a && out.id == "A-N1"));
    // Nothing is asked of B's server about A's id.
    let (changes, _) = graph_up::message_changes(&s, b, 100);
    assert!(changes.is_empty(), "B is asked to move nothing: {changes:?}");
}
