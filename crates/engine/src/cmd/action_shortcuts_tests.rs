// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Action Shortcuts (#2335): made, changed, ordered and removed by command, and run as one step
//! of the history on the messages they are run on.

use mailcraft_model::{ActionShortcut, FolderKind, Id, ShortcutStep};
use serde_json::{Map, Value, json};

use crate::agent::{Access, Class, Verdict, check, classify};
use crate::{CmdError, Session};

fn sample() -> Session {
    Session::new(crate::sample::mailbox(1_791_993_600, 0))
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn refused(s: &mut Session, id: &str, params: Value) -> String {
    match s.run(id, &params) {
        Ok(v) => panic!("{id} {params} ran: {v}"),
        Err(e) => e.to_string(),
    }
}

/// Two messages of the Inbox that aren't read, flagged or drafts.
fn two_messages(s: &mut Session) -> Vec<Id> {
    let account = s.mailbox.accounts[0].id;
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    let ids: Vec<Id> = s.mailbox.messages.values().filter(|m| m.folder == inbox && !m.draft).map(|m| m.id).take(2).collect();
    assert_eq!(ids.len(), 2);
    run(s, "mail.markUnread", json!({"ids": ids}));
    run(s, "mail.clearFlag", json!({"ids": ids}));
    ids
}

fn new_folder(s: &mut Session, name: &str) -> Id {
    let account = s.mailbox.accounts[0].id;
    run(s, "folder.new", json!({"name": name, "account": account, "parent": null}))["id"].as_u64().unwrap()
}

fn make(s: &mut Session, name: &str, steps: Value) -> u64 {
    run(s, "quickSteps.new", json!({"name": name, "steps": steps}))["id"].as_u64().unwrap()
}

#[test]
fn a_mailbox_starts_with_our_own_shortcuts() {
    let mut s = sample();
    let listed = run(&mut s, "quickSteps.manage", json!({}));
    let names: Vec<&str> = listed["shortcuts"].as_array().unwrap().iter().map(|x| x["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Read and archive", "Flag and reply", "Finished"]);
    assert!(listed["icons"].as_array().unwrap().iter().any(|i| i == "bolt"));
    assert!(listed["commands"].as_array().unwrap().iter().any(|c| c == "mail.move"));
    // Every starter's steps may run.
    for x in &s.mailbox.action_shortcuts {
        crate::cmd::action_shortcuts::check_steps(&x.steps).unwrap();
    }
}

#[test]
fn shortcuts_are_made_changed_ordered_and_removed() {
    let mut s = sample();
    let projects = new_folder(&mut s, "Projects");
    let made = run(
        &mut s,
        "quickSteps.new",
        json!({"name": "  To projects ", "icon": "folder", "key": 3, "steps": [{"command": "mail.markRead"}, {"command": "mail.move", "params": {"folder": projects}}, {"command": "mail.categorize", "params": {"category": "Blue category"}}]}),
    );
    let id = made["id"].as_u64().unwrap();
    assert_eq!(made["name"], "To projects");
    assert_eq!(made["key"], 3);
    // Categorize sets rather than toggles unless the step says otherwise.
    assert_eq!(made["steps"][2]["params"], json!({"category": "Blue category", "value": true}));
    assert_eq!(s.mailbox.action_shortcuts.last().map(|x| u64::from(x.id)), Some(id));

    run(&mut s, "quickSteps.edit", json!({"id": id, "name": "Projects", "key": null, "icon": "star"}));
    let x = s.mailbox.action_shortcuts.iter().find(|x| u64::from(x.id) == id).unwrap();
    assert_eq!((x.name.as_str(), x.key, x.icon.as_str(), x.steps.len()), ("Projects", 0, "star", 3));
    run(&mut s, "quickSteps.edit", json!({"id": id, "steps": [{"command": "mail.flag", "params": {"due": "2026-10-20"}}]}));
    assert_eq!(s.mailbox.action_shortcuts.iter().find(|x| u64::from(x.id) == id).unwrap().steps.len(), 1);

    // To the top, and past the end.
    run(&mut s, "quickSteps.move", json!({"id": id, "to": 0}));
    assert_eq!(u64::from(s.mailbox.action_shortcuts[0].id), id);
    run(&mut s, "quickSteps.move", json!({"id": id, "to": 1000}));
    assert_eq!(s.mailbox.action_shortcuts.last().map(|x| u64::from(x.id)), Some(id));

    // Each change is a step of the history.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(u64::from(s.mailbox.action_shortcuts[0].id), id);

    run(&mut s, "quickSteps.remove", json!({"id": id}));
    assert!(s.mailbox.action_shortcuts.iter().all(|x| u64::from(x.id) != id));
    assert!(refused(&mut s, "quickSteps.remove", json!({"id": id})).contains("no Action Shortcut"));
}

#[test]
fn what_cannot_be_a_shortcut_is_refused() {
    let mut s = sample();
    let before = s.mailbox.action_shortcuts.clone();
    let cases = [
        // No name, no steps, steps that aren't a list.
        json!({"name": "", "steps": [{"command": "mail.markRead"}]}),
        json!({"name": "x", "steps": []}),
        json!({"name": "x", "steps": "mail.markRead"}),
        json!({"name": "x"}),
        // A command that may not be a step: sending, deleting for good, the file, an account.
        json!({"name": "x", "steps": [{"command": "mail.deletePermanently"}]}),
        json!({"name": "x", "steps": [{"command": "mail.reply"}, {"command": "compose.send"}]}),
        json!({"name": "x", "steps": [{"command": "file.save"}]}),
        json!({"name": "x", "steps": [{"command": "account.remove"}]}),
        json!({"name": "x", "steps": [{"command": "quickSteps.run", "params": {"shortcut": 1}}]}),
        // A step naming messages, a file or anything else of its own.
        json!({"name": "x", "steps": [{"command": "mail.markRead", "params": {"ids": [1]}}]}),
        json!({"name": "x", "steps": [{"command": "mail.reply", "params": {"id": 1}}]}),
        json!({"name": "x", "steps": [{"command": "mail.move", "params": {"folder": 1, "path": "/etc"}}]}),
        json!({"name": "x", "steps": [{"command": "mail.markRead", "extra": 1}]}),
        json!({"name": "x", "steps": [{"command": "mail.markRead", "params": [1]}]}),
        // Writing in a message before one is started: it would be the owner's.
        json!({"name": "x", "steps": [{"command": "compose.set", "params": {"to": "x@example.org"}}, {"command": "mail.reply"}]}),
        // Too many steps; parameters too long.
        json!({"name": "x", "steps": vec![json!({"command": "mail.markRead"}); 13]}),
        json!({"name": "x", "steps": [{"command": "mail.reply"}, {"command": "compose.set", "params": {"body": "x".repeat(10_000)}}]}),
        // An icon not drawn, a key past 9, a parameter of none.
        json!({"name": "x", "icon": "<svg/>", "steps": [{"command": "mail.markRead"}]}),
        json!({"name": "x", "key": 10, "steps": [{"command": "mail.markRead"}]}),
        json!({"name": "x", "key": "1", "steps": [{"command": "mail.markRead"}]}),
        json!({"name": "x", "steps": [{"command": "mail.markRead"}], "folder": 3}),
    ];
    for params in cases {
        let _ = refused(&mut s, "quickSteps.new", params);
    }
    assert_eq!(s.mailbox.action_shortcuts, before);

    // A key another shortcut has.
    run(&mut s, "quickSteps.new", json!({"name": "One", "key": 1, "steps": [{"command": "mail.markRead"}]}));
    assert!(refused(&mut s, "quickSteps.new", json!({"name": "Two", "key": 1, "steps": [{"command": "mail.markRead"}]})).contains("Ctrl+Shift+1"));
    let first = u64::from(s.mailbox.action_shortcuts[0].id);
    assert!(refused(&mut s, "quickSteps.edit", json!({"id": first, "key": 1})).contains("Ctrl+Shift+1"));

    // No more than 50.
    while s.mailbox.action_shortcuts.len() < mailcraft_model::action_shortcuts::MAX_SHORTCUTS {
        make(&mut s, "More", json!([{"command": "mail.markRead"}]));
    }
    assert!(refused(&mut s, "quickSteps.new", json!({"name": "One too many", "steps": [{"command": "mail.markRead"}]})).contains("50"));
}

#[test]
fn a_run_is_one_step_of_the_history() {
    let mut s = sample();
    let ids = two_messages(&mut s);
    let projects = new_folder(&mut s, "Projects");
    let shortcut = make(
        &mut s,
        "File it",
        json!([{"command": "mail.markRead"}, {"command": "mail.flag"}, {"command": "mail.categorize", "params": {"category": "Blue category"}}, {"command": "mail.move", "params": {"folder": projects}}]),
    );
    let before = s.mailbox.clone();
    let steps = s.history.len();
    s.sel.messages = ids.clone();
    let answer = run(&mut s, "quickSteps.run", json!({"shortcut": shortcut}));
    assert_eq!(answer["steps"].as_array().map(Vec::len), Some(4));
    for id in &ids {
        let m = s.mailbox.message(*id).unwrap();
        assert!(m.read && m.flag != mailcraft_model::FlagStatus::None, "{id}");
        assert_eq!(m.folder, projects);
        assert!(m.categories.iter().any(|c| c == "Blue category"));
    }
    assert_eq!(s.history.len(), steps + 1, "one step, not one a command");
    assert_eq!(s.undo_label(), Some("Run Action Shortcut"));
    run(&mut s, "edit.undo", json!({}));
    for id in &ids {
        assert_eq!(s.mailbox.message(*id), before.message(*id), "{id} as it was");
    }
    // And Redo does it all again.
    run(&mut s, "edit.redo", json!({}));
    assert!(ids.iter().all(|id| s.mailbox.message(*id).is_some_and(|m| m.read && m.folder == projects)));
}

#[test]
fn a_step_that_fails_leaves_everything_as_it_was() {
    let mut s = sample();
    let ids = two_messages(&mut s);
    // A folder this mailbox hasn't (one a file names, say): the move fails.
    let none = 9_999_999;
    assert!(s.mailbox.folder(none).is_none());
    let shortcut = make(
        &mut s,
        "Read and file",
        json!([{"command": "mail.markRead"}, {"command": "mail.flag"}, {"command": "mail.move", "params": {"folder": none}}]),
    );
    // Something to redo, which a failed run keeps.
    run(&mut s, "mail.pin", json!({"ids": [ids[0]], "value": true}));
    run(&mut s, "edit.undo", json!({}));
    let (before, history, redo) = (s.mailbox.clone(), s.history.len(), s.redo.len());
    let why = refused(&mut s, "quickSteps.run", json!({"shortcut": shortcut, "ids": ids}));
    assert!(why.contains("Step 3") && why.contains("Read and file"), "{why}");
    assert!(s.mailbox == before, "the marks of steps 1 and 2 are taken back");
    assert_eq!((s.history.len(), s.redo.len()), (history, redo));
}

#[test]
fn a_reply_step_opens_a_message_the_later_steps_write_in() {
    let mut s = sample();
    let ids = two_messages(&mut s);
    let shortcut = make(
        &mut s,
        "Pass it on",
        json!([{"command": "mail.flag"}, {"command": "mail.forward"}, {"command": "compose.set", "params": {"to": "team@example.org"}}, {"command": "compose.highImportance"}]),
    );
    run(&mut s, "quickSteps.run", json!({"shortcut": shortcut, "ids": [ids[0]]}));
    let c = s.compose.as_ref().expect("the forward is open");
    assert_eq!(c.to, "team@example.org");
    // Nothing was sent: it waits in the window.
    assert!(s.mailbox.message(ids[0]).unwrap().flag != mailcraft_model::FlagStatus::None);

    // A reply to the one in focus, of several.
    let reply = make(&mut s, "Answer", json!([{"command": "mail.markRead"}, {"command": "mail.reply"}]));
    s.sel.messages = ids.clone();
    let answer = run(&mut s, "quickSteps.run", json!({"shortcut": reply}));
    assert!(answer["steps"][1]["answer"]["compose"].is_u64(), "{answer}");
    assert!(ids.iter().all(|id| s.mailbox.message(*id).unwrap().read));
}

#[test]
fn what_a_file_says_of_a_shortcut_is_checked_when_it_runs() {
    let mut s = sample();
    let ids = two_messages(&mut s);
    // A file can say anything: a step that may not run, one with parameters of its own.
    let step = |command: &str, params: Value| ShortcutStep { command: command.into(), params: params.as_object().cloned().unwrap_or_default() };
    s.mailbox.action_shortcuts.push(ActionShortcut {
        id: 90,
        name: "Bad".into(),
        steps: vec![step("mail.markRead", json!({})), step("mail.deletePermanently", json!({}))],
        ..Default::default()
    });
    s.mailbox.action_shortcuts.push(ActionShortcut {
        id: 91,
        name: "Path".into(),
        steps: vec![step("mail.move", json!({"folder": 1, "path": "x"}))],
        ..Default::default()
    });
    s.mailbox.action_shortcuts.push(ActionShortcut {
        id: 92,
        name: "Writes".into(),
        steps: vec![step("compose.set", json!({"to": "x@example.org"}))],
        ..Default::default()
    });
    s.mailbox.action_shortcuts.push(ActionShortcut { id: 93, name: "None".into(), steps: Vec::new(), ..Default::default() });
    let before = s.mailbox.clone();
    for shortcut in [90, 91, 92, 93] {
        let why = refused(&mut s, "quickSteps.run", json!({"shortcut": shortcut, "ids": ids}));
        assert!(!why.is_empty());
        assert!(s.mailbox == before, "{shortcut}");
    }
    // And one that isn't there, or isn't named.
    for params in
        [json!({"shortcut": 999, "ids": ids}), json!({"ids": ids}), json!({"shortcut": null, "ids": ids}), json!({"shortcut": "1", "ids": ids})]
    {
        assert!(matches!(s.run("quickSteps.run", &params), Err(CmdError::Params(_) | CmdError::Said(_) | CmdError::Failed(_))), "{params}");
    }
    // With nothing selected and nothing named, it isn't available.
    s.sel.messages.clear();
    assert!(matches!(s.run("quickSteps.run", &json!({"shortcut": 1})), Err(CmdError::Disabled(_))));
}

#[test]
fn an_agent_is_asked_what_the_strictest_step_needs() {
    let mut s = sample();
    let ids = two_messages(&mut s);
    let account = s.mailbox.accounts[0].id;
    let outbox = s.mailbox.folder_of_kind(account, FolderKind::Outbox).unwrap();
    let marks = make(&mut s, "Marks", json!([{"command": "mail.markRead"}, {"command": "mail.flag"}]));
    let sends = make(&mut s, "Into the Outbox", json!([{"command": "mail.markRead"}, {"command": "mail.move", "params": {"folder": outbox}}]));
    assert_eq!(classify(&s, "quickSteps.run", &json!({"shortcut": marks, "ids": ids})), Access::Safe);
    assert_eq!(classify(&s, "quickSteps.run", &json!({"shortcut": sends, "ids": ids})), Access::Owner(Class::Send));
    // Made or changed: the owner's say, as rules are.
    for id in ["quickSteps.new", "quickSteps.edit", "quickSteps.remove", "quickSteps.move"] {
        assert_eq!(classify(&s, id, &json!({})), Access::Owner(Class::Settings), "{id}");
    }
    assert_eq!(classify(&s, "quickSteps.manage", &json!({})), Access::Safe);
    // An agent names the messages: the selection is the owner's.
    s.sel.messages = ids.clone();
    assert!(matches!(check(&s, "quickSteps.run", &json!({"shortcut": marks}), &Class::ALL), Verdict::Refuse(w) if w.contains("`ids`")));
    assert!(matches!(check(&s, "quickSteps.run", &json!({"shortcut": marks, "ids": ids}), &[]), Verdict::Run));
    // What the owner is asked names the shortcut and its steps.
    let asked = crate::agent::describe(&s, "quickSteps.run", &json!({"shortcut": sends, "ids": ids}));
    assert!(asked.contains("Into the Outbox") && asked.contains("Move to Folder"), "{asked}");
    let made =
        crate::agent::describe(&s, "quickSteps.new", &json!({"name": "New one", "steps": [{"command": "mail.move", "params": {"folder": outbox}}]}));
    assert!(made.contains("New one") && made.contains("Outbox"), "{made}");
}

#[test]
fn shortcuts_are_kept_with_the_mailbox() {
    let mut s = sample();
    let id = make(&mut s, "Kept", json!([{"command": "mail.pin"}]));
    let bytes = serde_json::to_vec(&s.mailbox).unwrap();
    let back = mailcraft_model::from_json(&bytes, usize::MAX).unwrap();
    let kept = back.action_shortcuts.iter().find(|x| u64::from(x.id) == id).unwrap();
    assert_eq!(kept.steps[0].params, Map::from_iter([("value".to_string(), json!(true))]));
}

#[test]
fn an_agent_is_asked_about_every_class_the_steps_need() {
    // (CodeRabbit on #2519: of a Send and a Delete, of the same rank, one was dropped.)
    let mut s = sample();
    let ids = two_messages(&mut s);
    let account = s.mailbox.accounts[0].id;
    let outbox = s.mailbox.folder_of_kind(account, FolderKind::Outbox).unwrap();
    let deleted = s.mailbox.folder_of_kind(account, FolderKind::Deleted).unwrap();
    run(&mut s, "mail.move", json!({"ids": ids, "folder": deleted}));
    let both = make(&mut s, "Both", json!([{"command": "mail.delete"}, {"command": "mail.move", "params": {"folder": outbox}}]));
    let params = json!({"shortcut": both, "ids": ids});
    assert_eq!(classify(&s, "quickSteps.run", &params), Access::Owner(Class::Delete));
    assert_eq!(crate::agent::also(&s, "quickSteps.run", &params, Class::Delete), [Class::Send]);
    assert!(matches!(check(&s, "quickSteps.run", &params, &[Class::Delete]), Verdict::Ask(..)));
    assert!(matches!(check(&s, "quickSteps.run", &params, &[Class::Send]), Verdict::Ask(..)));
    assert!(matches!(check(&s, "quickSteps.run", &params, &[Class::Delete, Class::Send]), Verdict::Run));
    // A yes to the question, which names both, covers both.
    assert!(matches!(crate::agent::answered(&s, "quickSteps.run", &params, &[], Class::Delete), Verdict::Run));
}

#[test]
fn each_step_is_weighed_again_as_it_runs_for_an_agent() {
    // A Move into Deleted Items, then a Delete: weighed before the first, neither deletes for
    // good, but the Delete does once the Move has run (CodeRabbit on #2519).
    let mut s = sample();
    let ids = two_messages(&mut s);
    let account = s.mailbox.accounts[0].id;
    let deleted = s.mailbox.folder_of_kind(account, FolderKind::Deleted).unwrap();
    let gone = make(&mut s, "Gone", json!([{"command": "mail.move", "params": {"folder": deleted}}, {"command": "mail.delete"}]));
    let params = json!({"shortcut": gone, "ids": ids});
    assert_eq!(classify(&s, "quickSteps.run", &params), Access::Safe);
    let before = s.mailbox.clone();
    s.agent = Some(Vec::new());
    let why = refused(&mut s, "quickSteps.run", params.clone());
    assert!(why.contains("mail.delete") && why.contains("as a step of the shortcut"), "{why}");
    assert!(s.mailbox == before);
    // Allowed to delete, it runs.
    s.agent = Some(vec![Class::Delete]);
    run(&mut s, "quickSteps.run", params);
    assert!(ids.iter().all(|id| s.mailbox.message(*id).is_none()));
}

#[test]
fn a_step_that_writes_writes_in_the_message_its_shortcut_started() {
    // An agent's forward goes behind the message the owner is writing; what the shortcut writes
    // goes in the forward, never in the owner's (CodeRabbit on #2519).
    let mut s = sample();
    let ids = two_messages(&mut s);
    run(&mut s, "mail.new", json!({}));
    run(&mut s, "compose.set", json!({"subject": "Mine"}));
    let owners = s.compose_id().unwrap();
    assert!(s.compose.as_ref().unwrap().owner_changed);
    let pass = make(&mut s, "Pass it on", json!([{"command": "mail.forward"}, {"command": "compose.set", "params": {"to": "team@example.org"}}]));
    s.agent = Some(Vec::new());
    let answer = run(&mut s, "quickSteps.run", json!({"shortcut": pass, "ids": [ids[0]]}));
    s.agent = None;
    let forward = answer["steps"][0]["answer"]["compose"].as_u64().unwrap();
    assert_ne!(forward, owners);
    assert_eq!(s.compose_id(), Some(owners));
    let mine = s.composing_by_id(owners).unwrap();
    assert_eq!((mine.to.as_str(), mine.subject.as_str()), ("", "Mine"));
    assert_eq!(s.composing_by_id(forward).unwrap().to, "team@example.org");
}

#[test]
fn a_step_that_writes_runs_when_the_messages_are_gone() {
    // A Forward, then a Delete for good, then writing in the forward: no message of those it was
    // run on is left, but the forward is (CodeRabbit on #2519).
    let mut s = sample();
    let ids = two_messages(&mut s);
    let account = s.mailbox.accounts[0].id;
    let deleted = s.mailbox.folder_of_kind(account, FolderKind::Deleted).unwrap();
    run(&mut s, "mail.move", json!({"ids": ids, "folder": deleted}));
    let away = make(&mut s, "Away", json!([{"command": "mail.forward"}, {"command": "mail.delete"}, {"command": "compose.highImportance"}]));
    run(&mut s, "quickSteps.run", json!({"shortcut": away, "ids": [ids[0]]}));
    assert!(s.mailbox.message(ids[0]).is_none());
    assert_eq!(s.compose.as_ref().unwrap().importance, mailcraft_model::Importance::High);
    // A step that acts on the messages still needs one.
    let gone = make(&mut s, "Gone", json!([{"command": "mail.delete"}, {"command": "mail.flag"}]));
    let why = refused(&mut s, "quickSteps.run", json!({"shortcut": gone, "ids": [ids[1]]}));
    assert!(why.contains("no message left"), "{why}");
    assert!(s.mailbox.message(ids[1]).is_some());
}

#[test]
fn an_owners_yes_is_to_the_steps_it_was_asked_about() {
    // Two accounts, each with a folder Projects: the question names it by its path alone, so a
    // step changed to the other one reads the same, and is another shortcut (CodeRabbit on #2519).
    let mut s = sample();
    let ids = two_messages(&mut s);
    let account = s.mailbox.accounts[0].id;
    let other = run(&mut s, "account.add", json!({"email": "bo@lumen.example", "incoming": {"host": "imap.lumen.example"}}))["id"].as_u64().unwrap();
    let here = run(&mut s, "folder.new", json!({"name": "Projects", "account": account, "parent": null}))["id"].as_u64().unwrap();
    let there = run(&mut s, "folder.new", json!({"name": "Projects", "account": other, "parent": null}))["id"].as_u64().unwrap();
    let file = make(&mut s, "File it", json!([{"command": "mail.move", "params": {"folder": here}}]));
    let params = json!({"shortcut": file, "ids": ids});
    let what = crate::agent::describe(&s, "quickSteps.run", &params);
    let shown = crate::agent::bind::Shown::new(&s, "quickSteps.run", &params, &what).unwrap();
    assert_eq!(shown.check(&s, "quickSteps.run", &params), Ok(crate::agent::bind::Reach::All));
    let x = s.mailbox.action_shortcuts.iter_mut().find(|x| u64::from(x.id) == file).unwrap();
    x.steps[0].params.insert("folder".into(), json!(there));
    assert_eq!(crate::agent::describe(&s, "quickSteps.run", &params), what);
    assert!(shown.check(&s, "quickSteps.run", &params).is_err());
}

#[test]
fn a_move_step_takes_the_messages_into_another_accounts_folder() {
    // A Move step may name a folder of another account (#2483). The messages keep their ids there,
    // so the steps after it still act on them, and one Undo takes it all back.
    let mut s = sample();
    let ids = two_messages(&mut s);
    let other = run(&mut s, "account.add", json!({"email": "bo@lumen.example", "incoming": {"host": "imap.lumen.example"}}))["id"].as_u64().unwrap();
    let there = run(&mut s, "folder.new", json!({"name": "Projects", "account": other, "parent": null}))["id"].as_u64().unwrap();
    let shortcut = make(
        &mut s,
        "To Bo's projects",
        json!([{"command": "mail.markRead"}, {"command": "mail.move", "params": {"folder": there}}, {"command": "mail.flag"}]),
    );
    // Its server gets the messages: an agent is asked as for a send.
    assert_eq!(classify(&s, "quickSteps.run", &json!({"shortcut": shortcut, "ids": ids})), Access::Owner(Class::Send));
    let before = s.mailbox.clone();
    s.sel.messages = ids.clone();
    let answer = run(&mut s, "quickSteps.run", json!({"shortcut": shortcut}));
    assert_eq!(answer["steps"].as_array().map(Vec::len), Some(3));
    for id in &ids {
        let m = s.mailbox.message(*id).unwrap();
        assert_eq!((m.account, m.folder), (other, there), "{id} in the other account's folder");
        assert!(m.read && m.flag != mailcraft_model::FlagStatus::None, "{id}: the steps before and after the move");
    }
    run(&mut s, "edit.undo", json!({}));
    for id in &ids {
        assert_eq!(s.mailbox.message(*id), before.message(*id), "{id} as it was");
    }
}

#[test]
fn undoing_a_change_of_the_shortcuts_is_a_change_of_settings() {
    let mut s = sample();
    make(&mut s, "Kept", json!([{"command": "mail.pin"}]));
    assert!(s.undo_changes_settings(false));
    assert_eq!(s.undo_reverts(false), Some(Class::Settings));
    run(&mut s, "edit.undo", json!({}));
    assert!(s.undo_changes_settings(true));
}
