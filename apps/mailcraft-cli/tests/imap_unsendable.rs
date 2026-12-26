// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A message in the Outbox with a recipient that isn't an address is held with why, said once,
//! and goes once the address is put right (#1686). Fake servers and invented mail only.
#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "../../../crates/net/src/fake.rs"]
mod fake;

use fake::{Fake, FakeSmtp, SmtpWorld};
use mailcraft_engine::Session;
use mailcraft_engine::cmd::account::{apply_sync, sync_request};
use mailcraft_model::{Id, Mailbox};
use serde_json::json;

const PASSWORD: &str = "hunter2";

/// One run, taken in; returns the problems it told.
fn sync(s: &mut Session, account: Id) -> Vec<String> {
    let mut request = sync_request(s, account).unwrap();
    request.password = PASSWORD.into();
    let taken = apply_sync(s, mailcraft_net::sync(&request)).unwrap();
    taken["errors"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(str::to_string)).collect()
}

fn send(s: &mut Session, account: Id, to: &str, subject: &str) -> Id {
    s.run("mail.new", &json!({"account": account, "to": to, "subject": subject, "body": "Hello."})).unwrap();
    s.run("compose.send", &json!({})).unwrap()["id"].as_u64().unwrap()
}

#[test]
fn an_address_that_cannot_be_used_is_said_once_and_can_be_put_right() {
    let smtp: FakeSmtp = Fake::smtp(SmtpWorld { user: "ada@example.org".into(), password: PASSWORD.into(), auth: true, ..Default::default() });
    let mut s = Session::at(Mailbox::with_local_account("", ""), 1_800_000_000, 0);
    // (No incoming server: only the Outbox is this run's business.)
    let added = json!({"email": "ada@example.org", "outgoing": {"host": "127.0.0.1", "port": smtp.port, "security": "none"}});
    let account = s.run("account.add", &added).unwrap()["id"].as_u64().unwrap();
    let bad = send(&mut s, account, "adä@example.org", "To me");
    send(&mut s, account, "kit@example.org", "To Kit");

    let why = "\"adä@example.org\" isn't an address mail can be sent to";
    assert_eq!(sync(&mut s, account), [format!("Couldn't send 'To me': {why}. It is held in the Outbox.")]);
    assert_eq!(s.mailbox.message(bad).unwrap().held, format!("It wasn't sent: {why}. Change it, or send it again."));
    assert_eq!(smtp.world().delivered.len(), 1, "the other message went");

    assert!(sync(&mut s, account).is_empty(), "said once");
    assert_eq!(smtp.world().delivered.len(), 1);

    s.run("mail.resend", &json!({"id": bad})).unwrap();
    s.run("compose.set", &json!({"to": "ada@example.org"})).unwrap();
    s.run("compose.send", &json!({})).unwrap();
    assert!(sync(&mut s, account).is_empty());
    assert_eq!(smtp.world().delivered.len(), 2);
    assert_eq!(smtp.world().delivered[1].recipients, ["ada@example.org"]);
}
