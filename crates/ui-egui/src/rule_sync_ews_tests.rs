// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Rules kept on an Exchange server, in the window (#2110): the EWS host is given the account's
//! own server and password, what it brings is taken in, Outlook's own copy of the rules is removed
//! only on the owner's yes, which is spent once a change went with it, and File › Info says where
//! the rules stand. Hosts are fakes; every address is invented.

use std::collections::VecDeque;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use egui_kittest::kittest::Queryable as _;
use mailcraft_engine::Session;
use mailcraft_model::remote_rules::{RemoteRule, RuleOpKind, RuleOutcome, RuleResult, RulesDownload, RulesUploaded};
use mailcraft_model::{Condition, Id};
use serde_json::json;

use crate::dialogs::Dialog;
use crate::rule_sync::{EwsRulesJob, Permission, RulesResult};
use crate::{MailApp, Services};

const OWNER: &str = "noor@example.org";
const URL: &str = "https://exchange.example.org/EWS/Exchange.asmx";
const NOW: i64 = 1_791_993_600;

/// What each job was given: its server, its password, how many changes, and whether it was to
/// remove Outlook's copy.
type Jobs = Arc<Mutex<Vec<(String, String, usize, bool)>>>;
type Answers = Arc<Mutex<VecDeque<RulesResult>>>;

fn window() -> (MailApp, Id, Answers, Jobs) {
    let mut app = MailApp::new(Session::at(mailcraft_model::Mailbox::with_local_account("", ""), NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(true);
    let owner = app.execute("account.add", json!({"email": OWNER, "kind": "exchange", "ews": {"url": URL}})).unwrap()["id"].as_u64().unwrap();
    app.passwords.insert(owner, "pw-1".into());
    let (answers, jobs): (Answers, Jobs) = Default::default();
    let (to_answer, log) = (answers.clone(), jobs.clone());
    app.services.ews_rules = Some(Box::new(move |job: EwsRulesJob| {
        log.lock().unwrap().push((job.request.url.clone(), job.secret.clone(), job.request.upload.ops.len(), job.remove_outlook_copy));
        let (tx, rx) = mpsc::channel();
        tx.send(to_answer.lock().unwrap().pop_front().unwrap_or_default()).unwrap();
        rx
    }));
    (app, owner, answers, jobs)
}

fn server_rule(id: &str, name: &str) -> RemoteRule {
    RemoteRule {
        id: id.into(),
        name: name.into(),
        sequence: 1,
        enabled: true,
        conditions: vec![Condition::SubjectContains(vec!["board".into()])],
        unknown: vec!["IsSigned".into()],
        ..Default::default()
    }
}

fn read_whole(owner: Id, rules: Vec<RemoteRule>) -> RulesResult {
    RulesResult { account: owner, download: Some(RulesDownload { account: owner, email: OWNER.into(), complete: true, rules }), ..Default::default() }
}

fn new_rule(app: &mut MailApp, owner: Id) -> Id {
    let made = app
        .execute(
            "rules.add",
            json!({"name": "Shop", "account": owner, "conditions": [{"type": "fromContains", "value": "shop@example.org"}], "actions": [{"type": "markRead"}]}),
        )
        .unwrap();
    made["id"].as_u64().unwrap()
}

#[test]
fn the_server_s_rules_are_read_with_the_account_s_own_server_and_password() {
    let (mut app, owner, answers, jobs) = window();
    answers.lock().unwrap().push_back(read_whole(owner, vec![server_rule("dCsAAABjzvA=", "Board papers")]));
    assert!(app.rules_tick_at(0.0));
    app.poll_rules();
    assert_eq!(jobs.lock().unwrap()[0], (URL.to_string(), "pw-1".to_string(), 0, false));
    let r = app.session.mailbox.rules.iter().find(|r| r.name == "Board papers").cloned().unwrap();
    assert!(r.on_server() && !r.known());
    let (line, again) = app.rules_line(owner).unwrap();
    assert!(!again && line.contains("shown"), "{line}");
    // Not the Microsoft account's one line: no sign-in page for an Exchange server account.
    assert!(app.sync_line(owner).is_none());
}

#[test]
fn nothing_goes_without_the_password() {
    let (mut app, _, _, jobs) = window();
    app.passwords.clear();
    assert!(!app.rules_tick_at(0.0));
    assert!(jobs.lock().unwrap().is_empty());
}

#[test]
fn outlook_s_copy_is_removed_only_on_the_owner_s_yes_and_once() {
    let (mut app, owner, answers, jobs) = window();
    answers.lock().unwrap().push_back(read_whole(owner, Vec::new()));
    assert!(app.rules_tick_at(0.0));
    app.poll_rules();
    let made = new_rule(&mut app, owner);
    // The job finds Outlook's copy: nothing was sent, and the owner is asked.
    answers.lock().unwrap().push_back(RulesResult { outlook_copy: true, ..read_whole(owner, Vec::new()) });
    assert!(app.rules_tick_at(10.0 * 60_000.0));
    app.poll_rules();
    assert_eq!(jobs.lock().unwrap()[1], (URL.to_string(), "pw-1".to_string(), 1, false));
    assert!(app.rules_held(owner));
    app.rules_tick_at(10.0 * 60_000.0 + 1.0);
    assert!(matches!(&app.dialog, Some(Dialog::Confirm { command, .. }) if command == "ui.removeOutlookRules"), "{:?}", app.dialog.is_some());
    assert_eq!(app.session.driver.rules.perm.get(&owner), Some(&Permission::Asking));
    // Closed unanswered: a no, and File › Info offers Ask again.
    app.set_dialog(None);
    app.rules_tick_at(10.0 * 60_000.0 + 2.0);
    assert_eq!(app.session.driver.rules.perm.get(&owner), Some(&Permission::Declined));
    let (line, again) = app.rules_line(owner).unwrap();
    assert!(again, "{line}");
    assert!(jobs.lock().unwrap().iter().all(|(.., remove)| !remove));
    // Nothing is allowed without the yes said as meant ("confirmed"); with it, the next change removes the copy.
    assert!(app.execute("ui.removeOutlookRules", json!({"account": owner})).is_err());
    let outcome = RuleOutcome { kind: RuleOpKind::Create, rule: made, id: "dCsAAAB00001=".into(), result: RuleResult::Done, ..Default::default() };
    let uploaded = RulesUploaded { account: owner, email: OWNER.into(), outcomes: vec![outcome], token_refused: false };
    answers.lock().unwrap().push_back(RulesResult { uploaded: Some(uploaded), ..read_whole(owner, Vec::new()) });
    app.execute("ui.removeOutlookRules", json!({"account": owner, "confirmed": true})).unwrap();
    app.poll_rules();
    let last = jobs.lock().unwrap().last().cloned().unwrap();
    assert_eq!((last.2, last.3), (1, true));
    // Spent: the next change asks again if Outlook makes another copy.
    assert!(!app.session.driver.rules.remove_outlook_copy.contains(&owner));
}

#[test]
fn a_password_the_server_turns_down_is_forgotten() {
    let (mut app, owner, answers, _) = window();
    answers.lock().unwrap().push_back(RulesResult {
        account: owner,
        auth_refused: true,
        errors: vec!["The rules on the server couldn't be read: the server turned the password down".into()],
        ..Default::default()
    });
    assert!(app.rules_tick_at(0.0));
    app.poll_rules();
    assert!(!app.passwords.contains_key(&owner));
}

#[test]
fn the_question_names_the_account_and_what_is_lost() {
    let (mut app, owner, _, _) = window();
    assert!(app.ask_outlook_copy(owner));
    app.session.driver.set_auto_sync(false);
    let mut h =
        egui_kittest::Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
            |ui, app: &mut MailApp| {
                let ctx = ui.ctx().clone();
                app.logic(&ctx);
                app.ui(ui);
            },
            app,
        );
    h.run_steps(6);
    assert!(h.query_by_label("Remove Outlook's Copy of the Rules").is_some());
    assert!(h.query_by_label_contains("Outlook's copy of the rules of noor@example.org").is_some());
}
