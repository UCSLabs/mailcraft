// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Rules kept on an Exchange server (#2110): an Exchange server account keeps a rule there when
//! the server can run it, in the same model as a Microsoft account's; what stays here says why; an
//! Outlook rule with parts not known here is only switched, moved and deleted; the host is given
//! the account's own server; and an agent needs the owner for what changes the server's rules.

use mailcraft_model::remote_rules::{RemoteRule, RuleOpKind, RuleOutcome, RuleResult, RulesDownload, RulesUpload, RulesUploaded};
use mailcraft_model::{Action, Condition, FolderKind, Id, Keep, ServerFolder};
use serde_json::{Value, json};

use super::rules_remote::{apply_rule_outcomes, edited_on_exchange, ews_rules_request, merge_rules, rule_accounts, rule_upload};
use crate::Session;
use crate::agent::{self, Access, Class};

const EMAIL: &str = "owner@example.org";
const URL: &str = "https://exchange.example.org/EWS/Exchange.asmx";

/// A session with an Exchange server account whose Inbox and a folder of its own are on the server.
fn session() -> (Session, Id, Id) {
    let mut s = Session::empty();
    let added = s.run("account.add", &json!({"email": EMAIL, "kind": "exchange", "ews": {"url": URL, "username": "CORP\\owner"}})).unwrap();
    let account = added["id"].as_u64().unwrap();
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    s.mailbox.folder_mut(inbox).unwrap().server = Some(ServerFolder { id: "AAMkInbox=".into(), name: "Inbox".into(), ..Default::default() });
    let made = run(&mut s, "folder.new", json!({"name": "Newsletters", "parent": inbox}));
    let news = made["id"].as_u64().unwrap();
    s.mailbox.folder_mut(news).unwrap().server = Some(ServerFolder { id: "AAMkNews=".into(), name: "Newsletters".into(), ..Default::default() });
    (s, account, news)
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn add(s: &mut Session, account: Id, name: &str, conditions: Value, actions: Value) -> Id {
    run(s, "rules.add", json!({"name": name, "account": account, "conditions": conditions, "actions": actions}))["id"].as_u64().unwrap()
}

fn outlook_rule() -> RemoteRule {
    RemoteRule {
        id: "dCsAAABjzvA=".into(),
        name: "Board papers".into(),
        sequence: 1,
        enabled: true,
        conditions: vec![Condition::SubjectContains(vec!["board".into()])],
        move_to: "AAMkNews=".into(),
        unknown: vec!["IsSigned".into(), "Actions.ForwardAsAttachmentToRecipients".into()],
        ..Default::default()
    }
}

#[test]
fn an_exchange_server_account_keeps_a_rule_on_its_server_when_the_server_can_run_it() {
    let (mut s, account, news) = session();
    assert!(s.mailbox.keeps_rules(account) && s.mailbox.keeps_rules_on_exchange(account));
    assert_eq!(rule_accounts(&s.mailbox), vec![account]);
    let filed = add(&mut s, account, "News", json!([{"type": "fromContains", "value": "digest"}]), json!([{"type": "moveTo", "value": news}]));
    let flags = add(&mut s, account, "Flag", json!([{"type": "hasAttachment"}]), json!([{"type": "flag"}]));
    let keep = |s: &Session, id: Id| s.mailbox.rules.iter().find(|r| r.id == id).map(|r| r.keep).unwrap();
    assert_eq!((keep(&s, filed), keep(&s, flags)), (Keep::Server, Keep::Here));
    let listed = run(&mut s, "rules.list", json!({"account": account}));
    let why = listed["rules"].as_array().unwrap().iter().find(|r| r["name"] == "Flag").map(|r| r["why"].clone()).unwrap();
    assert_eq!(why, "the server can't flag mail");
    // What is told to the server: the rule whole, its folder by the server's id.
    let upload = rule_upload(&s.mailbox, account).unwrap();
    let [op] = upload.ops.as_slice() else { panic!("{:?}", upload.ops) };
    assert_eq!((op.kind, op.body.as_ref().map(|b| b.move_to.as_str())), (RuleOpKind::Create, Some("AAMkNews=")));
}

#[test]
fn an_online_archive_or_an_account_without_a_usable_server_keeps_none_there() {
    let (mut s, account, _) = session();
    if let Some(server) = s.mailbox.accounts.iter_mut().find(|a| a.id == account).and_then(|a| a.ews.as_mut()) {
        server.url = "http://exchange.example.org/EWS/Exchange.asmx".into();
    }
    assert!(!s.mailbox.keeps_rules(account));
    let id = add(&mut s, account, "Here", json!([{"type": "hasAttachment"}]), json!([{"type": "markRead"}]));
    assert_eq!(s.mailbox.rules.iter().find(|r| r.id == id).map(|r| r.keep), Some(Keep::Here));
    assert!(ews_rules_request(&s, account, RulesUpload::default()).is_err());
}

#[test]
fn an_outlook_rule_with_unknown_parts_is_shown_and_only_switched_moved_and_deleted() {
    let (mut s, account, news) = session();
    merge_rules(&mut s.mailbox, &RulesDownload { account, email: EMAIL.into(), complete: true, rules: vec![outlook_rule()] }).unwrap();
    let r = s.mailbox.rules.iter().find(|r| r.name == "Board papers").cloned().unwrap();
    assert!(!r.known() && r.on_server());
    let listed = run(&mut s, "rules.list", json!({"account": account}));
    let entry = listed["rules"].as_array().unwrap().iter().find(|e| e["name"] == "Board papers").cloned().unwrap();
    assert_eq!(entry["unknownParts"], json!(["IsSigned", "Actions.ForwardAsAttachmentToRecipients"]));
    // Switched off here: what goes up is the switch alone, by the server's id, never the rule.
    run(&mut s, "rules.enable", json!({"id": r.id, "value": false}));
    let upload = rule_upload(&s.mailbox, account).unwrap();
    let [op] = upload.ops.as_slice() else { panic!("{:?}", upload.ops) };
    assert_eq!((op.kind, op.id.as_str(), op.enabled, op.body.is_none()), (RuleOpKind::Update, "dCsAAABjzvA=", Some(false), true));
    // Another rule made meanwhile goes up whole; the Outlook rule is still only switched.
    add(&mut s, account, "News", json!([{"type": "fromContains", "value": "digest"}]), json!([{"type": "moveTo", "value": news}]));
    let upload = rule_upload(&s.mailbox, account).unwrap();
    assert!(upload.ops.iter().filter(|op| op.id == "dCsAAABjzvA=").all(|op| op.body.is_none()));
    assert_eq!(upload.ops.iter().filter(|op| op.kind == RuleOpKind::Create).count(), 1);
}

#[test]
fn the_host_is_given_the_account_s_own_server_and_nothing_to_log() {
    let (s, account, _) = session();
    let upload = RulesUpload { account, email: EMAIL.into(), ops: Vec::new() };
    let request = ews_rules_request(&s, account, upload).unwrap();
    assert_eq!((request.url.as_str(), request.username.as_str(), request.email.as_str()), (URL, "CORP\\owner", EMAIL));
    let logged = format!("{request:?}");
    assert!(!logged.contains("exchange.example.org") && !logged.contains("owner@"), "{logged}");
}

#[test]
fn an_agent_needs_the_owner_to_change_the_server_s_rules() {
    let (mut s, account, _) = session();
    merge_rules(&mut s.mailbox, &RulesDownload { account, email: EMAIL.into(), complete: true, rules: vec![outlook_rule()] }).unwrap();
    let id = s.mailbox.rules.iter().find(|r| r.name == "Board papers").map(|r| r.id).unwrap();
    // Deleting a rule the server has is deleting there, where undo doesn't reach.
    assert_eq!(agent::classify(&s, "rules.remove", &json!({"id": id})), Access::Owner(Class::Delete));
    // A rule that deletes mail, made to go to the server, is classed as Delete.
    let deletes =
        json!({"name": "Shop", "account": account, "conditions": [{"type": "fromContains", "value": "shop"}], "actions": [{"type": "delete"}]});
    assert_eq!(agent::classify(&s, "rules.add", &deletes), Access::Owner(Class::Delete));
    // And so is one that moves mail into Deleted Items.
    let bin = s.mailbox.folder_of_kind(account, FolderKind::Deleted).unwrap();
    s.mailbox.folder_mut(bin).unwrap().server = Some(ServerFolder { id: "AAMkBin=".into(), name: "Deleted Items".into(), ..Default::default() });
    let binned = json!({"name": "Bin", "account": account, "conditions": [{"type": "fromContains", "value": "spam"}], "actions": [{"type": "moveTo", "value": bin}]});
    assert_eq!(agent::classify(&s, "rules.add", &binned), Access::Owner(Class::Delete));
    // Switching a server rule with parts not known here is too (what it does isn't known).
    assert_eq!(agent::classify(&s, "rules.enable", &json!({"id": id, "value": true})), Access::Owner(Class::Delete));
    // The owner's yes to removing Outlook's copy of the rules is never an agent's to give.
    assert_eq!(agent::access("ui.removeOutlookRules"), Some(Access::Owner(Class::Delete)));
    let _ = Action::Delete;
}

/// A rule every part of which is known here, as the Exchange server has it.
fn known_rule() -> RemoteRule {
    RemoteRule {
        id: "dCsAAABjzvB=".into(),
        name: "Newsletters".into(),
        sequence: 2,
        enabled: true,
        conditions: vec![Condition::From(vec!["news@example.org".into()])],
        actions: vec![Action::MarkRead],
        ..Default::default()
    }
}

fn download(account: Id, rules: Vec<RemoteRule>) -> RulesDownload {
    RulesDownload { account, email: EMAIL.into(), complete: true, rules }
}

/// The rule `name`, changed as an edit command changes it (#2110).
fn edit(s: &mut Session, name: &str, change: impl FnOnce(&mut mailcraft_model::Rule)) -> Id {
    let i = s.mailbox.rules.iter().position(|r| r.name == name).unwrap();
    let old = s.mailbox.rules[i].clone();
    let mut new = old.clone();
    change(&mut new);
    if let Some(gone) = edited_on_exchange(&old, &mut new) {
        s.mailbox.rule_gone.push(gone);
    }
    s.mailbox.rules[i] = new;
    old.id
}

#[test]
fn a_server_rule_changed_whole_goes_whole_and_stays_so_until_the_server_says() {
    let (mut s, account, news) = session();
    merge_rules(&mut s.mailbox, &download(account, vec![known_rule()])).unwrap();
    let id = edit(&mut s, "Newsletters", |r| {
        r.name = "News, filed".into();
        r.conditions.push(Condition::SubjectContains(vec!["weekly".into()]));
        r.actions = vec![Action::MoveTo(news), Action::MarkRead];
    });
    let rule = |s: &Session| s.mailbox.rules.iter().find(|r| r.id == id).cloned().unwrap();
    assert!(rule(&s).changed_here());
    // What goes up: the rule whole, by the server's id, its folder by the server's.
    let upload = rule_upload(&s.mailbox, account).unwrap();
    let [op] = upload.ops.as_slice() else { panic!("{:?}", upload.ops) };
    let body = op.body.clone().unwrap();
    assert_eq!((op.kind, op.id.as_str(), op.edit, op.enabled, op.sequence), (RuleOpKind::Update, "dCsAAABjzvB=", 1, None, None));
    assert_eq!((body.name.as_str(), body.move_to.as_str(), body.actions.clone()), ("News, filed", "AAMkNews=", vec![Action::MarkRead]));
    // A read before the server has it keeps the change.
    merge_rules(&mut s.mailbox, &download(account, vec![known_rule()])).unwrap();
    assert_eq!(rule(&s).name, "News, filed");
    assert_eq!(rule(&s).conditions.len(), 2);
    // Changed again meanwhile: the answer for the first change doesn't count for the second.
    edit(&mut s, "News, filed", |r| r.name = "News, filed again".into());
    let told = |result, edit| RulesUploaded {
        account,
        email: EMAIL.into(),
        outcomes: vec![RuleOutcome { kind: RuleOpKind::Update, rule: id, id: "dCsAAABjzvB=".into(), result, edit, ..Default::default() }],
        token_refused: false,
    };
    apply_rule_outcomes(&mut s.mailbox, &told(RuleResult::Done, 1)).unwrap();
    assert!(rule(&s).changed_here());
    apply_rule_outcomes(&mut s.mailbox, &told(RuleResult::Done, 2)).unwrap();
    assert!(!rule(&s).changed_here());
    assert!(rule_upload(&s.mailbox, account).unwrap().ops.is_empty());
}

#[test]
fn a_change_the_server_refuses_gives_the_rule_back_as_the_server_has_it() {
    let (mut s, account, _) = session();
    merge_rules(&mut s.mailbox, &download(account, vec![known_rule()])).unwrap();
    let id = edit(&mut s, "Newsletters", |r| r.name = "Not taken".into());
    let refused = RulesUploaded {
        account,
        email: EMAIL.into(),
        outcomes: vec![RuleOutcome {
            kind: RuleOpKind::Update,
            rule: id,
            id: "dCsAAABjzvB=".into(),
            result: RuleResult::Refused,
            edit: 1,
            error: "the Exchange server refused it".into(),
            ..Default::default()
        }],
        token_refused: false,
    };
    let merged = apply_rule_outcomes(&mut s.mailbox, &refused).unwrap();
    assert!(merged.messages.iter().any(|m| m.contains("Not taken")), "{:?}", merged.messages);
    merge_rules(&mut s.mailbox, &download(account, vec![known_rule()])).unwrap();
    let r = s.mailbox.rules.iter().find(|r| r.id == id).unwrap();
    assert_eq!(r.name, "Newsletters");
    assert!(!r.changed_here());
}

#[test]
fn a_server_rule_kept_here_after_a_change_leaves_the_server() {
    let (mut s, account, _) = session();
    merge_rules(&mut s.mailbox, &download(account, vec![known_rule()])).unwrap();
    let id = edit(&mut s, "Newsletters", |r| {
        r.actions.push(Action::Flag);
        r.keep = Keep::Here;
    });
    let r = s.mailbox.rules.iter().find(|r| r.id == id).unwrap();
    assert!(r.server.is_none() && r.keep == Keep::Here);
    // The server is told to delete its copy, never to change it.
    let upload = rule_upload(&s.mailbox, account).unwrap();
    let [op] = upload.ops.as_slice() else { panic!("{:?}", upload.ops) };
    assert_eq!((op.kind, op.id.as_str()), (RuleOpKind::Delete, "dCsAAABjzvB="));
}

#[test]
fn an_outlook_rule_with_unknown_parts_or_a_read_only_one_is_never_sent_whole() {
    let (mut s, account, _) = session();
    let read_only = RemoteRule { id: "dCsAAABjzvC=".into(), name: "Locked".into(), read_only: true, ..known_rule() };
    merge_rules(&mut s.mailbox, &download(account, vec![outlook_rule(), read_only])).unwrap();
    for rule in s.mailbox.rules.iter_mut() {
        rule.name = format!("{} (changed)", rule.name);
        rule.mark_edited();
    }
    // (The edit command refuses both; a change that got here anyway is never sent.)
    assert!(rule_upload(&s.mailbox, account).unwrap().ops.is_empty());
}

#[test]
fn a_change_whole_is_told_to_an_exchange_server_alone() {
    let mut s = Session::empty();
    let added = s.run("account.add", &json!({"email": "ms@example.org", "kind": "microsoft"})).unwrap();
    let account = added["id"].as_u64().unwrap();
    assert!(s.mailbox.keeps_rules(account) && !s.mailbox.keeps_rules_on_exchange(account));
    merge_rules(&mut s.mailbox, &RulesDownload { account, email: "ms@example.org".into(), complete: true, rules: vec![known_rule()] }).unwrap();
    let i = s.mailbox.rules.iter().position(|r| r.name == "Newsletters").unwrap();
    s.mailbox.rules[i].name = "Changed".into();
    s.mailbox.rules[i].mark_edited();
    // (Graph's host is told only of a switch or a move: a change whole would be lost there.)
    assert!(rule_upload(&s.mailbox, account).unwrap().ops.is_empty());
}
