// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The buttons of an agent's question (#566), and what the agent is told when the message it asked
//! to send is sent while the question is up (#3628).

use std::sync::mpsc::Receiver;

use mailcraft_engine::Session;
use mailcraft_engine::agent::Class;
use mailcraft_model::FolderKind;
use serde_json::{Value, json};

use crate::agent_gate::{WAIT_MS, answer, expire, forget, verbs};
use crate::control::{ControlRequest, Outcome};
use crate::{MailApp, Services};

#[test]
fn a_rule_made_or_switched_on_isnt_answered_with_delete() {
    for id in ["rules.add", "rules.keepOnServer", "rules.enable", "rules.move"] {
        assert_eq!(verbs(Class::Delete, id), (tl!("Allow"), tl!("Don't Allow")), "{id}");
    }
    for id in ["rules.fromMessage", "rules.remove", "mail.delete"] {
        assert_eq!(verbs(Class::Delete, id), (tl!("Delete"), tl!("Don't Delete")), "{id}");
    }
}

const NOW: i64 = 1_791_993_600;
const OWN: &str = "avery@mail.example";

/// The window with a message being written, from an account that can send at a set time, and its id.
fn writing() -> (MailApp, u64) {
    let mut a = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    a.autosave = false;
    a.session.driver.set_auto_sync(false);
    a.execute(
        "account.add",
        json!({"email": OWN, "incoming": {"host": "imap.mail.example"}, "outgoing": {"host": "smtp.mail.example", "port": 587, "security": "starttls"}}),
    )
    .unwrap();
    let message = write(&mut a);
    (a, message)
}

fn write(a: &mut MailApp) -> u64 {
    let account = a.session.mailbox.accounts.iter().find(|x| x.email == OWN).unwrap().id;
    let new = json!({"account": account, "to": "someone@example.org", "subject": "Lunch on Friday"});
    a.execute("mail.new", new).unwrap()["compose"].as_u64().unwrap()
}

/// `command` from an agent that was allowed nothing in advance: the owner is asked.
fn asked(a: &mut MailApp, command: &str, params: Value) -> Receiver<Value> {
    let (req, rx) = ControlRequest::new("engine.execute", json!({"command": command, "params": params}));
    let out = crate::control::handle(a, &egui::Context::default(), &req.from_agent(vec![]));
    assert!(matches!(out, Outcome::Pending), "{command} asks first");
    rx
}

/// What the agent was told: that the message has gone and isn't to be sent again (`true`), or
/// something else that didn't work.
fn told_it_was_sent(rx: &Receiver<Value>) -> bool {
    let said = rx.try_recv().expect("an answer");
    assert_eq!(said["ok"], false, "{said}");
    let error = said["error"].as_str().unwrap();
    let sent = error.contains("don't send it again");
    assert_ne!(sent, error.contains("nothing was done"), "{error}");
    // (A `reason` would say that nobody knows, or that it was not carried out, #3298.)
    assert!(!sent || said["reason"].is_null(), "{said}");
    sent
}

fn sent(a: &MailApp) -> usize {
    let out: Vec<u64> = a.session.mailbox.folders.iter().filter(|f| matches!(f.kind, FolderKind::Outbox | FolderKind::Sent)).map(|f| f.id).collect();
    a.session.mailbox.messages.values().filter(|m| out.contains(&m.folder) && m.subject == "Lunch on Friday").count()
}

/// The owner sends the message from its own window while the question about it is up. However the
/// question ends, the agent isn't told that nothing was done.
#[test]
fn an_agent_is_told_that_its_message_was_sent_while_the_owner_was_asked() {
    let ends: [(&str, fn(&mut MailApp)); 5] = [
        ("yes", |a| answer(a, true)),
        ("no", |a| answer(a, false)),
        ("nobody answers", |a| expire(a, crate::now_ms() + WAIT_MS + 1.0)),
        ("another mailbox", forget),
        ("MailCraft closes", MailApp::answer_before_leaving),
    ];
    for command in ["compose.send", "compose.sendLater"] {
        for own in ["compose.send", "compose.sendLater"] {
            for (how, end) in ends {
                let (mut a, message) = writing();
                let later = json!({"compose": message, "at": NOW + 86_400});
                let rx = asked(&mut a, command, later.clone());
                a.run(own, later).unwrap();
                end(&mut a);
                assert!(told_it_was_sent(&rx), "{command}, sent with {own}, {how}");
                assert_eq!((sent(&a), a.asking.len()), (1, 0), "{command}, sent with {own}, {how}");
            }
        }
    }
}

/// The question that names no message is about the one that was being written when it came up.
#[test]
fn a_question_that_names_no_message_knows_which_was_sent() {
    for command in ["compose.send", "compose.sendLater"] {
        let (mut a, message) = writing();
        let rx = asked(&mut a, command, json!({"at": NOW + 86_400}));
        let other = write(&mut a);
        a.run("compose.send", json!({"compose": message})).unwrap();
        answer(&mut a, true);
        assert!(told_it_was_sent(&rx), "{command}");
        assert_eq!((sent(&a), a.session.compose_id()), (1, Some(other)), "{command}");
    }
}

/// Two agents ask to send the same message: once the first has the owner's yes, the second is told
/// that it has gone.
#[test]
fn a_second_agent_is_told_that_the_first_one_sent_the_message() {
    let (mut a, message) = writing();
    let first = asked(&mut a, "compose.send", json!({"compose": message}));
    let second = asked(&mut a, "compose.send", json!({"compose": message}));
    answer(&mut a, true);
    assert_eq!(first.try_recv().unwrap()["ok"], true);
    answer(&mut a, true);
    assert!(told_it_was_sent(&second));
    assert_eq!(sent(&a), 1);
}

/// Taken back out of the Outbox meanwhile, the message is somebody's to correct and send: told that
/// nothing was done, the agent would send one beside it.
#[test]
fn a_message_taken_back_out_of_the_outbox_isnt_the_agents_to_send_again() {
    let (mut a, message) = writing();
    let rx = asked(&mut a, "compose.send", json!({"compose": message}));
    let queued = a.run("compose.sendLater", json!({"compose": message, "at": NOW + 86_400})).unwrap()["id"].clone();
    a.run("mail.cancelSend", json!({"id": queued})).unwrap();
    assert_eq!(sent(&a), 0);
    answer(&mut a, false);
    assert!(told_it_was_sent(&rx));
}

/// Nothing is said of a message that wasn't sent: another one was, the owner's Send was refused, the
/// message was closed before another was sent, or the question isn't about sending it.
#[test]
fn an_agent_is_not_told_of_a_message_that_was_not_sent() {
    let (mut a, message) = writing();
    let other = write(&mut a);
    let rx = asked(&mut a, "compose.send", json!({"compose": message}));
    a.run("compose.send", json!({"compose": other})).unwrap();
    answer(&mut a, false);
    assert!(!told_it_was_sent(&rx), "another message was sent");

    let rx = asked(&mut a, "compose.send", json!({"compose": message}));
    a.execute("compose.set", json!({"compose": message, "to": ""})).unwrap();
    a.execute("compose.send", json!({"compose": message})).unwrap_err();
    answer(&mut a, false);
    assert!(!told_it_was_sent(&rx), "the owner's Send was refused");

    let rx = asked(&mut a, "compose.send", json!({"compose": message}));
    a.execute("compose.close", json!({"compose": message})).unwrap();
    let other = write(&mut a);
    a.run("compose.send", json!({"compose": other})).unwrap();
    answer(&mut a, true);
    assert!(!told_it_was_sent(&rx), "the message was closed, and another one sent");

    let message = write(&mut a);
    let contact = *a.session.mailbox.contacts.keys().next().unwrap();
    let rx = asked(&mut a, "people.delete", json!({"id": contact}));
    a.run("compose.send", json!({"compose": message})).unwrap();
    answer(&mut a, false);
    assert!(!told_it_was_sent(&rx), "a question about something else");
}
