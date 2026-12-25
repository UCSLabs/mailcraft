// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What was asked for through the control channel and wasn't answered: a request whose caller
//! stopped waiting is left alone, and closing answers the rest and keeps a message that was begun
//! ([`crate::control_leaving`]). Every address is invented.

use std::path::PathBuf;
use std::sync::mpsc;

use mailcraft_engine::{Session, store};
use mailcraft_model::{FolderKind, Mailbox};
use serde_json::json;

use crate::{ControlRequest, MailApp, Services};

struct Temp(PathBuf);

impl Temp {
    fn new(name: &str) -> Temp {
        let dir = std::env::temp_dir().join(format!("mailcraft-control-leaving-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Temp(dir)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A window over a mailbox file, with an account.
struct Rig {
    app: MailApp,
    ctx: egui::Context,
    path: PathBuf,
    _tmp: Temp,
}

fn rig(name: &str) -> Rig {
    let tmp = Temp::new(name);
    let path = tmp.0.join("mailbox.mailcraft");
    let mut app = MailApp::new(Session::empty(), Services::default());
    app.autosave = true;
    app.session.path = Some(path.clone());
    let server = |port| json!({"host": "mail.example.org", "port": port, "security": "tls"});
    app.execute("account.add", json!({"email": "noor@example.org", "incoming": server(993), "outgoing": server(465)})).unwrap();
    Rig { app, ctx: egui::Context::default(), path, _tmp: tmp }
}

impl Rig {
    fn on_disk(&self) -> Mailbox {
        store::open(&self.path).unwrap().mailbox
    }
}

fn asked(app: &mut MailApp, requests: Vec<ControlRequest>) {
    let (tx, rx) = mpsc::channel();
    for request in requests {
        tx.send(request).unwrap();
    }
    app.control_rx = Some(rx);
}

/// A window that was busy for a minute doesn't do what its caller was told it hadn't done, and may
/// have asked for again.
#[test]
fn a_request_whose_caller_stopped_waiting_is_left_alone() {
    let mut r = rig("late");
    let (late, late_answer) = ControlRequest::new("engine.execute", json!({"command": "mail.new", "params": {"subject": "Late"}}));
    let (now, now_answer) = ControlRequest::new("engine.execute", json!({"command": "mail.new", "params": {"subject": "Now"}}));
    let said = crate::control::unanswered(late.ticket(), false);
    assert!(said["error"].as_str().unwrap().contains("was not carried out"), "{said}");
    assert_eq!(said["reason"], json!("notTakenIn"));
    asked(&mut r.app, vec![late, now]);
    r.app.logic(&r.ctx);
    assert!(late_answer.try_recv().is_err());
    assert_eq!(now_answer.try_recv().unwrap()["ok"], json!(true));
    assert_eq!(r.app.session.compose.as_ref().map(|c| c.subject.as_str()), Some("Now"));
}

/// A send that the window hadn't taken in when it closed: its caller is told, and the message is in
/// Drafts, where closing puts it. So is one that the owner was still being asked about.
#[test]
fn a_send_that_came_as_the_window_closed_is_answered_and_the_message_is_in_drafts() {
    let mut r = rig("asked");
    let new = json!({"to": "ines@example.org", "subject": "Asked for", "body": "Half past two."});
    // As `send_message` of the MCP server does: nothing is changed in it after.
    let (begin, begun) = ControlRequest::new("engine.execute", json!({"command": "mail.new", "params": new}));
    asked(&mut r.app, vec![begin.from_agent(Vec::new())]);
    r.app.logic(&r.ctx);
    let compose = begun.try_recv().unwrap()["result"]["compose"].clone();
    let send = json!({"command": "compose.send", "params": {"compose": compose}});
    let (agents, agents_answer) = ControlRequest::new("engine.execute", send.clone());
    asked(&mut r.app, vec![agents.from_agent(Vec::new())]);
    r.app.logic(&r.ctx);
    assert_eq!(r.app.asking.len(), 1, "the owner is asked");
    let (script, script_answer) = ControlRequest::new("engine.execute", send);
    asked(&mut r.app, vec![script]);
    assert!(r.app.close_requested());
    r.app.save_on_exit().unwrap();
    let said = |answer: serde_json::Value| (answer["ok"].clone(), answer["error"].as_str().unwrap().to_string());
    let (ok, why) = said(script_answer.try_recv().unwrap());
    assert!(ok == json!(false) && why.contains("was not carried out"), "{why}");
    let (ok, why) = said(agents_answer.try_recv().unwrap());
    assert!(ok == json!(false) && why.contains("nothing was done"), "{why}");
    // Whoever asks now is told as well: the channel is closed.
    assert!(r.app.control_rx.is_none());
    let mailbox = r.on_disk();
    let kinds: Vec<FolderKind> =
        mailbox.messages.values().filter(|m| m.subject == "Asked for").map(|m| mailbox.folder(m.folder).unwrap().kind).collect();
    assert_eq!(kinds, [FolderKind::Drafts]);
}
