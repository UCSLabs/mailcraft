// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! A rule that forwards or redirects mail (#566): only a Microsoft account's server does it, so
//! such a rule is that server's or nothing, does nothing here until the server has it, and is
//! left out of Run Rules Now; an agent asks for it as for sending. The server's side is written
//! out by hand, as `mailcraft-net` brings it.

use mailcraft_model::remote_rules::{RemoteRule, RuleOutcome, RuleResult, RulesDownload, RulesUploaded};
use mailcraft_model::{Action, Condition, FlagStatus, FolderKind, Id, Keep, Message, Rule, ServerRule};
use serde_json::{Value, json};

use super::rules_remote::{apply_rule_changes, mark_sent, merge_rules, rule_upload};
use crate::Session;
use crate::agent::{Access, Class, also, classify, describe};

const EMAIL: &str = "owner@example.org";

/// A session with a Microsoft account kept in step through Graph and one of this computer: their
/// ids.
fn session() -> (Session, Id, Id) {
    let mut s = Session::empty();
    let account = s.run("account.add", &json!({"email": EMAIL, "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    let local = s.run("account.add", &json!({"email": "me@example.org"})).unwrap()["id"].as_u64().unwrap();
    (s, account, local)
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.run(id, &params).unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn rule(s: &Session, id: Id) -> &Rule {
    s.mailbox.rules.iter().find(|r| r.id == id).unwrap_or_else(|| panic!("no rule {id}"))
}

/// The rule "To the bookkeeper": invoices forwarded to the bookkeeper and marked read, for
/// `account`'s mail.
fn bookkeeper(account: Id) -> Value {
    json!({"name": "To the bookkeeper", "account": account, "conditions": [{"type": "subjectContains", "value": "invoice"}],
           "actions": [{"type": "forwardTo", "value": ["books@example.org", "Ann@Example.org"]}, {"type": "markRead"}]})
}

/// An invoice arrived in `account`'s Inbox: its id.
fn invoice(s: &mut Session, account: Id) -> Id {
    let folder = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    s.mailbox.add_message(Message { folder, account, subject: "Invoice 42".into(), ..Default::default() }).unwrap()
}

/// The server has rule `id` now, by the id `there`.
fn taken(s: &mut Session, id: Id, there: &str) {
    let r = s.mailbox.rules.iter_mut().find(|r| r.id == id).unwrap();
    r.server = Some(ServerRule { id: there.into(), synced_enabled: true, ..Default::default() });
}

#[test]
fn a_rule_that_forwards_is_kept_on_a_microsoft_accounts_server_and_refused_elsewhere() {
    let (mut s, account, local) = session();
    let made = run(&mut s, "rules.add", bookkeeper(account));
    assert_eq!(made["keep"], "server");
    let id = made["id"].as_u64().unwrap();
    assert_eq!(rule(&s, id).actions[0], Action::ForwardTo(vec!["books@example.org".into(), "Ann@Example.org".into()]));
    assert!(rule(&s, id).forwards() && rule(&s, id).waiting());
    // Never on this computer: not asked for, not on an account whose rules stay here.
    let mut here = bookkeeper(account);
    here["server"] = json!(false);
    let refused = [
        here,
        bookkeeper(local),
        // More people than a rule forwards to, all its forwarding together; not an address.
        json!({"name": "Many", "account": account, "conditions": [{"type": "toMe"}],
               "actions": [{"type": "forwardTo", "value": (1..=6).map(|i| format!("a{i}@example.org")).collect::<Vec<_>>()},
                           {"type": "redirectTo", "value": (1..=5).map(|i| format!("b{i}@example.org")).collect::<Vec<_>>()}]}),
        json!({"name": "Odd", "account": account, "conditions": [{"type": "toMe"}], "actions": [{"type": "forwardTo", "value": "Ann Smith"}]}),
        // What the server can't keep with it: one way twice, a flag.
        json!({"name": "Twice", "account": account, "conditions": [{"type": "toMe"}],
               "actions": [{"type": "forwardTo", "value": "a@example.org"}, {"type": "forwardTo", "value": "b@example.org"}]}),
        json!({"name": "Flagged", "account": account, "conditions": [{"type": "toMe"}],
               "actions": [{"type": "redirectTo", "value": "a@example.org"}, {"type": "flag"}]}),
    ];
    for params in refused {
        assert!(s.run("rules.add", &params).is_err(), "{params}");
    }
    assert_eq!(s.mailbox.rules.len(), 1);
    // A long address is read whole, never cut into somebody else's; one longer than an address
    // can be is refused.
    let long = format!("a@{}.{}.{}.{}.example", "b".repeat(60), "c".repeat(60), "d".repeat(60), "e".repeat(30));
    assert!(long.len() > 200 && long.len() <= 254);
    let made = json!({"name": "Long", "account": account, "conditions": [{"type": "toMe"}], "actions": [{"type": "forwardTo", "value": long}]});
    let long_id = run(&mut s, "rules.add", made)["id"].as_u64().unwrap();
    assert_eq!(rule(&s, long_id).actions, [Action::ForwardTo(vec![long.clone()])]);
    run(&mut s, "rules.remove", json!({"id": long_id}));
    let longer = format!("a@{}.{}", "f".repeat(40), long.trim_start_matches("a@"));
    assert!(longer.len() > 254);
    let refused =
        json!({"name": "Longer", "account": account, "conditions": [{"type": "toMe"}], "actions": [{"type": "forwardTo", "value": longer}]});
    assert!(s.run("rules.add", &refused).is_err());
    assert_eq!(s.mailbox.rules.len(), 1);
    // A rule kept here that is changed into one that forwards goes to the server, as a new one
    // does; kept here (`server`: false), it is refused, and stays as it was.
    let marks = run(
        &mut s,
        "rules.add",
        json!({"name": "Marks", "account": account, "conditions": [{"type": "toMe"}], "actions": [{"type": "markRead"}], "server": false}),
    );
    let marks = marks["id"].as_u64().unwrap();
    assert_eq!(rule(&s, marks).keep, Keep::Here);
    let forwarding = json!({"id": marks, "actions": [{"type": "forwardAsAttachmentTo", "value": "a@example.org"}]});
    let mut here = forwarding.clone();
    here["server"] = json!(false);
    assert!(s.run("rules.edit", &here).is_err());
    assert_eq!((rule(&s, marks).actions.clone(), rule(&s, marks).keep), (vec![Action::MarkRead], Keep::Here));
    run(&mut s, "rules.edit", forwarding);
    assert_eq!(rule(&s, marks).actions, [Action::ForwardAsAttachmentTo(vec!["a@example.org".into()])]);
    assert_eq!(rule(&s, marks).keep, Keep::Server);
    // One that can't go there (a flag: the server's rules don't flag mail) isn't changed into one
    // that forwards.
    let flags =
        run(&mut s, "rules.add", json!({"name": "Flags", "account": account, "conditions": [{"type": "toMe"}], "actions": [{"type": "flag"}]}));
    let flags = flags["id"].as_u64().unwrap();
    assert_eq!(rule(&s, flags).keep, Keep::Here);
    let flagging = json!({"id": flags, "actions": [{"type": "flag"}, {"type": "forwardTo", "value": "a@example.org"}]});
    assert!(s.run("rules.edit", &flagging).is_err());
    assert_eq!(rule(&s, flags).actions, [Action::Flag]);
    // One kept on the server is.
    let changed = json!({"id": id, "name": "To the bookkeeper", "conditions": [{"type": "subjectContains", "value": "invoice"}],
                         "actions": [{"type": "redirectTo", "value": "books@example.org"}]});
    run(&mut s, "rules.edit", changed);
    assert_eq!(rule(&s, id).actions, [Action::RedirectTo(vec!["books@example.org".into()])]);
    // An edit holds to the same: at most 10 people in all, one list of people for each way.
    let many = json!({"id": id, "actions": [{"type": "forwardTo", "value": (1..=6).map(|i| format!("a{i}@example.org")).collect::<Vec<_>>()},
                                            {"type": "redirectTo", "value": (1..=5).map(|i| format!("b{i}@example.org")).collect::<Vec<_>>()}]});
    let twice =
        json!({"id": id, "actions": [{"type": "redirectTo", "value": "books@example.org"}, {"type": "redirectTo", "value": "ann@example.org"}]});
    for params in [many, twice] {
        assert!(s.run("rules.edit", &params).is_err(), "{params}");
    }
    assert_eq!(rule(&s, id).actions, [Action::RedirectTo(vec!["books@example.org".into()])]);
}

/// Run Rules Now does none of what a rule that forwards does, but its stop holds, as it does on
/// the server: the rules after it leave that mail alone.
#[test]
fn run_rules_now_keeps_the_stop_of_a_rule_that_forwards() {
    let (mut s, account, _) = session();
    let mut first = bookkeeper(account);
    first["stop"] = json!(true);
    let id = run(&mut s, "rules.add", first)["id"].as_u64().unwrap();
    taken(&mut s, id, "r1");
    let after = json!({"name": "Bills", "account": account, "conditions": [{"type": "subjectContains", "value": "invoice"}],
                       "actions": [{"type": "flag"}]});
    run(&mut s, "rules.add", after);
    let message = invoice(&mut s, account);
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    assert_eq!(run(&mut s, "rules.run", json!({"folder": inbox})), json!({"matched": 0}));
    assert_eq!(s.mailbox.message(message).unwrap().flag, FlagStatus::None);
    // Without the stop, the rule after it runs.
    s.mailbox.rules.iter_mut().find(|r| r.id == id).unwrap().stop = false;
    assert_eq!(run(&mut s, "rules.run", json!({"folder": inbox})), json!({"matched": 1}));
    assert_ne!(s.mailbox.message(message).unwrap().flag, FlagStatus::None);
}

#[test]
fn it_does_nothing_here_until_the_server_has_it_and_run_rules_now_leaves_it_out() {
    let (mut s, account, _) = session();
    let id = run(&mut s, "rules.add", bookkeeper(account))["id"].as_u64().unwrap();
    let clock = s.rule_clock();
    // Waiting for the server: it doesn't run, so it marks nothing read here.
    let first = invoice(&mut s, account);
    assert!(s.mailbox.apply_rules(first, &clock).is_empty());
    assert!(!s.mailbox.message(first).unwrap().read);
    // The server has it: it ran there, before the mail came.
    taken(&mut s, id, "r1");
    let second = invoice(&mut s, account);
    assert!(s.mailbox.apply_rules(second, &clock).is_empty());
    assert!(!s.mailbox.message(second).unwrap().read);
    // Run Rules Now leaves it out, the rule alone or with the rest: nothing is forwarded from here.
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    assert_eq!(run(&mut s, "rules.run", json!({"folder": inbox})), json!({"matched": 0}));
    assert_eq!(run(&mut s, "rules.run", json!({"folder": inbox, "id": id})), json!({"matched": 0}));
    assert!(!s.mailbox.message(first).unwrap().read && !s.mailbox.message(second).unwrap().read);
    // Neither does one the server didn't take, kept here meanwhile.
    let r = s.mailbox.rules.iter_mut().find(|r| r.id == id).unwrap();
    (r.server, r.keep, r.refused) = (None, Keep::Here, "400".into());
    let third = invoice(&mut s, account);
    assert!(s.mailbox.apply_rules(third, &clock).is_empty());
    assert!(!s.mailbox.message(third).unwrap().read);
}

#[test]
fn forwarding_goes_up_whole_and_comes_back_as_the_same_rule() {
    let (mut s, account, _) = session();
    let id = run(&mut s, "rules.add", bookkeeper(account))["id"].as_u64().unwrap();
    let upload = rule_upload(&s.mailbox, account).unwrap();
    let made = upload.ops.first().and_then(|op| op.body.clone()).unwrap();
    assert!(made.actions.contains(&Action::ForwardTo(vec!["books@example.org".into(), "Ann@Example.org".into()])), "{:?}", made.actions);
    mark_sent(&mut s, &upload);
    let outcomes = upload
        .ops
        .iter()
        .map(|op| RuleOutcome { kind: op.kind, rule: op.rule, id: "r1".into(), result: RuleResult::Done, status: 201, ..Default::default() })
        .collect();
    apply_rule_changes(&mut s, &RulesUploaded { account, email: EMAIL.into(), outcomes, token_refused: false }).unwrap();
    assert!(rule(&s, id).on_server());
    // The server gives its people back in its own order and case: the same rule.
    let there = RemoteRule {
        id: "r1".into(),
        name: "To the bookkeeper".into(),
        sequence: 1,
        enabled: true,
        conditions: vec![Condition::SubjectContains(vec!["INVOICE".into()])],
        actions: vec![Action::MarkRead, Action::ForwardTo(vec!["ann@example.org".into(), "BOOKS@example.org".into()])],
        ..Default::default()
    };
    merge_rules(&mut s.mailbox, &RulesDownload { account, email: EMAIL.into(), complete: true, rules: vec![there] }).unwrap();
    assert_eq!(s.mailbox.rules.len(), 1);
    assert!(rule(&s, id).forwards() && rule(&s, id).on_server());
    // Nothing of it was changed here since: nothing goes up again.
    assert!(rule(&s, id).changed_parts().is_empty(), "{:?}", rule(&s, id).changed_parts());
    assert!(rule_upload(&s.mailbox, account).unwrap().ops.is_empty());
}

#[test]
fn an_agent_asks_as_for_sending_before_a_rule_forwards_mail() {
    let (mut s, account, local) = session();
    let params = bookkeeper(account);
    assert_eq!(classify(&s, "rules.add", &params), Access::Owner(Class::Send));
    // A change of the rules besides, in the same question.
    assert_eq!(also(&s, "rules.add", &params, Class::Send), [Class::Settings]);
    let said = describe(&s, "rules.add", &params);
    assert!(said.contains("forward it to books@example.org, Ann@Example.org"), "{said}");
    let id = run(&mut s, "rules.add", params)["id"].as_u64().unwrap();
    taken(&mut s, id, "r1");
    // Beside it, a change to the server's rules of its account asks so too, and names it.
    let other =
        json!({"name": "News", "account": account, "conditions": [{"type": "fromContains", "value": "news"}], "actions": [{"type": "markRead"}]});
    assert_eq!(classify(&s, "rules.add", &other), Access::Owner(Class::Send));
    let said = describe(&s, "rules.add", &other);
    assert!(said.contains("\u{201c}To the bookkeeper\u{201d} forwards mail"), "{said}");
    // One of this computer, or another account's, doesn't reach the server's rules.
    let mut here = other.clone();
    here["server"] = json!(false);
    assert_eq!(classify(&s, "rules.add", &here), Access::Owner(Class::Settings));
    let elsewhere = json!({"name": "Mine", "account": local, "conditions": [{"type": "toMe"}], "actions": [{"type": "markRead"}]});
    assert_eq!(classify(&s, "rules.add", &elsewhere), Access::Owner(Class::Settings));
    // Switching it off forwards less; switching it on again forwards.
    assert_eq!(classify(&s, "rules.enable", &json!({"id": id, "value": false})), Access::Owner(Class::Settings));
    run(&mut s, "rules.enable", json!({"id": id, "value": false}));
    assert_eq!(classify(&s, "rules.enable", &json!({"id": id, "value": true})), Access::Owner(Class::Send));
    // Run Rules Now leaves it out: nothing is sent.
    let inbox = s.mailbox.folder_of_kind(account, FolderKind::Inbox).unwrap();
    assert_ne!(classify(&s, "rules.run", &json!({"folder": inbox})), Access::Owner(Class::Send));
    // An undo that brings it back switched on asks so too.
    run(&mut s, "rules.enable", json!({"id": id, "value": true}));
    run(&mut s, "rules.remove", json!({"id": id}));
    assert_eq!(s.undo_reverts(false), Some(Class::Send));
}

/// Edit Rule (`rules.edit`, #1177): an edit that leaves a switched-on rule forwarding mail asks as
/// for sending, and the question names the people; a rule switched off forwards nothing.
#[test]
fn an_agents_edit_asks_as_for_sending_when_the_rule_forwards_after_it() {
    let (mut s, account, _) = session();
    let made = json!({"name": "Invoices", "account": account, "conditions": [{"type": "subjectContains", "value": "invoice"}],
                      "actions": [{"type": "markRead"}]});
    let id = run(&mut s, "rules.add", made)["id"].as_u64().unwrap();
    assert_eq!(rule(&s, id).keep, Keep::Server);
    assert_ne!(classify(&s, "rules.edit", &json!({"id": id, "name": "Bills"})), Access::Owner(Class::Send));
    // Made to forward.
    let forwarding = json!({"id": id, "actions": [{"type": "forwardTo", "value": "books@example.org"}]});
    assert_eq!(classify(&s, "rules.edit", &forwarding), Access::Owner(Class::Send));
    let said = describe(&s, "rules.edit", &forwarding);
    assert!(said.contains("forward it to books@example.org"), "{said}");
    run(&mut s, "rules.edit", forwarding);
    // Changed again while it forwards: to other people, or only renamed.
    let others = json!({"id": id, "actions": [{"type": "redirectTo", "value": "ann@example.org"}]});
    assert_eq!(classify(&s, "rules.edit", &others), Access::Owner(Class::Send));
    assert!(describe(&s, "rules.edit", &others).contains("redirect it to ann@example.org"));
    assert_eq!(classify(&s, "rules.edit", &json!({"id": id, "name": "Bills"})), Access::Owner(Class::Send));
    // Switched off, it forwards nothing, changed or not.
    run(&mut s, "rules.enable", json!({"id": id, "value": false}));
    assert_ne!(classify(&s, "rules.edit", &json!({"id": id, "name": "Bills"})), Access::Owner(Class::Send));
    run(&mut s, "rules.enable", json!({"id": id, "value": true}));
    // Another rule of the account taken off the server beside it changes the server's rules too.
    let news = json!({"name": "News", "account": account, "conditions": [{"type": "fromContains", "value": "news"}],
                      "actions": [{"type": "markRead"}]});
    let news = run(&mut s, "rules.add", news)["id"].as_u64().unwrap();
    taken(&mut s, news, "r2");
    let off = json!({"id": news, "server": false});
    assert_eq!(classify(&s, "rules.edit", &off), Access::Owner(Class::Send));
    assert!(describe(&s, "rules.edit", &off).contains("\u{201c}Invoices\u{201d} forwards mail"), "{}", describe(&s, "rules.edit", &off));
}

#[test]
fn an_agents_keep_on_server_asks_as_for_sending_only_when_it_puts_a_rule_that_forwards_there() {
    let (mut s, account, _) = session();
    let id = run(&mut s, "rules.add", bookkeeper(account))["id"].as_u64().unwrap();
    taken(&mut s, id, "r1");
    // Kept there already: nothing changes, nothing more is forwarded.
    let keep = json!({"id": id});
    assert_ne!(classify(&s, "rules.keepOnServer", &keep), Access::Owner(Class::Send));
    // One for every account's mail, kept here, as a mailbox file can hold it: its server forwards
    // from the moment it has it.
    let r = s.mailbox.rules.iter_mut().find(|r| r.id == id).unwrap();
    (r.account, r.keep, r.server) = (0, Keep::Here, None);
    assert_eq!(classify(&s, "rules.keepOnServer", &json!({"id": id, "account": account})), Access::Owner(Class::Send));
}

#[test]
fn a_rule_that_forwards_with_parts_not_known_here_still_forwards_beside_a_change() {
    let (mut s, account, _) = session();
    let id = run(&mut s, "rules.add", bookkeeper(account))["id"].as_u64().unwrap();
    taken(&mut s, id, "r1");
    let r = s.mailbox.rules.iter_mut().find(|r| r.id == id).unwrap();
    r.server.as_mut().unwrap().unknown = vec!["isVoicemail".into()];
    assert!(!rule(&s, id).known());
    // Its server runs it whole: a change beside it may let more mail reach it.
    let other =
        json!({"name": "News", "account": account, "conditions": [{"type": "fromContains", "value": "news"}], "actions": [{"type": "markRead"}]});
    assert_eq!(classify(&s, "rules.add", &other), Access::Owner(Class::Send));
    let said = describe(&s, "rules.add", &other);
    assert!(said.contains("\u{201c}To the bookkeeper\u{201d} forwards mail"), "{said}");
    // So does an undo that changes the rules beside it.
    run(&mut s, "rules.add", other);
    assert_eq!(s.undo_reverts(false), Some(Class::Send));
}

#[test]
fn a_server_rule_forwarding_to_a_long_address_in_other_letters_comes_back_whole() {
    // 200 letters, 400 bytes: as long as the command takes it.
    let address = format!("{}@example.org", "\u{e9}".repeat(200));
    let mut there = RemoteRule {
        id: "r1".into(),
        name: "To the bookkeeper".into(),
        enabled: true,
        conditions: vec![Condition::SubjectContains(vec!["invoice".into()])],
        actions: vec![Action::ForwardTo(vec![address.clone()])],
        ..Default::default()
    };
    there.tidy();
    assert!(there.unknown.is_empty(), "{:?}", there.unknown);
    assert_eq!(there.actions, [Action::ForwardTo(vec![address])]);
}

#[test]
fn a_server_rule_whose_forwarding_couldnt_be_read_still_forwards_beside_a_change() {
    // From the server: one forwards to someone with no whole address, one redirects in a way not
    // read here, one forwards past the parts kept. None is read as forwarding, and their servers
    // forward all the same.
    let remote = |id: &str, name: &str, actions: Vec<Action>, unknown: Vec<String>| RemoteRule {
        id: id.into(),
        name: name.into(),
        sequence: 1,
        enabled: true,
        conditions: vec![Condition::SubjectContains(vec!["invoice".into()])],
        actions,
        unknown,
        ..Default::default()
    };
    for there in [
        remote("r1", "To the board", vec![Action::ForwardTo(vec!["The board".into()])], Vec::new()),
        remote("r2", "To the office", vec![Action::MarkRead], vec!["redirectTo".into()]),
        // Its forwarding past the parts a rule keeps.
        remote(
            "r3",
            "To the archive",
            (1..=20).map(|n| Action::Categorize(format!("Tag {n}"))).chain([Action::ForwardTo(vec!["archive@example.org".into()])]).collect(),
            Vec::new(),
        ),
    ] {
        let (mut s, account, _) = session();
        let mut there = there;
        there.tidy();
        let name = there.name.clone();
        merge_rules(&mut s.mailbox, &RulesDownload { account, email: EMAIL.into(), complete: true, rules: vec![there] }).unwrap();
        let r = s.mailbox.rules.iter().find(|r| r.name == name).unwrap();
        assert!(!r.known() && !r.forwards(), "{name}");
        let id = r.id;
        let other =
            json!({"name": "News", "account": account, "conditions": [{"type": "fromContains", "value": "news"}], "actions": [{"type": "markRead"}]});
        assert_eq!(classify(&s, "rules.add", &other), Access::Owner(Class::Send), "{name}");
        let said = describe(&s, "rules.add", &other);
        assert!(said.contains(&format!("\u{201c}{name}\u{201d} forwards mail")), "{said}");
        // Switched on again, it forwards again: by the command, and by a redo.
        run(&mut s, "rules.enable", json!({"id": id, "value": false}));
        assert_eq!(classify(&s, "rules.enable", &json!({"id": id, "value": true})), Access::Owner(Class::Send), "{name}");
        run(&mut s, "rules.enable", json!({"id": id, "value": true}));
        assert!(s.undo());
        assert_eq!(s.undo_reverts(true), Some(Class::Send), "{name}");
    }
}

/// Mail whose rules wait to read it: a rule that forwards stops none of the rules after it while
/// its server hasn't got it, as it doesn't when they run, so what they read is brought in; once
/// the server has it, its stop holds.
#[test]
fn a_rule_that_forwards_stops_no_waiting_rules_until_its_server_has_it() {
    let (mut s, account, _) = session();
    let mut first = bookkeeper(account);
    first["stop"] = json!(true);
    let id = run(&mut s, "rules.add", first)["id"].as_u64().unwrap();
    let words = json!({"name": "Plans", "account": account, "conditions": [{"type": "bodyContains", "value": "plan"}],
                       "actions": [{"type": "markRead"}], "server": false});
    run(&mut s, "rules.add", words);
    let waiting = mailcraft_model::RulesWaiting { deferred: true, ..Default::default() };
    let m = Message { account, subject: "Invoice 42".into(), rules_waiting: Some(Box::new(waiting)), ..Default::default() };
    assert!(s.mailbox.rule_parts(&m).words);
    taken(&mut s, id, "r1");
    assert!(!s.mailbox.rule_parts(&m).words);
}

/// A rule switched off here still forwards until its server is told (#566): a change beside it
/// meanwhile, as removing a rule before it that stopped the rest, asks as for sending.
#[test]
fn a_rule_switched_off_here_forwards_until_its_server_has_that() {
    let (mut s, account, _) = session();
    let id = run(&mut s, "rules.add", bookkeeper(account))["id"].as_u64().unwrap();
    taken(&mut s, id, "r1");
    let boss = json!({"name": "Boss", "account": account, "conditions": [{"type": "fromContains", "value": "boss"}],
                      "actions": [{"type": "markRead"}], "stop": true});
    let boss = run(&mut s, "rules.add", boss)["id"].as_u64().unwrap();
    taken(&mut s, boss, "r2");
    run(&mut s, "rules.enable", json!({"id": id, "value": false}));
    let remove = json!({"id": boss});
    assert_eq!(classify(&s, "rules.remove", &remove), Access::Owner(Class::Send));
    assert!(describe(&s, "rules.remove", &remove).contains("\u{201c}To the bookkeeper\u{201d} forwards mail"));
    // Once its server has it off, it forwards nothing.
    s.mailbox.rules.iter_mut().find(|r| r.id == id).unwrap().server.as_mut().unwrap().synced_enabled = false;
    assert_ne!(classify(&s, "rules.remove", &remove), Access::Owner(Class::Send));
}

/// One the server refused, kept on this computer, forwards nothing (#566): a change beside it, or
/// switching it on, isn't asked as a send, nor named as forwarding.
#[test]
fn a_rule_the_server_refused_forwards_nothing() {
    let (mut s, account, _) = session();
    let id = run(&mut s, "rules.add", bookkeeper(account))["id"].as_u64().unwrap();
    let r = s.mailbox.rules.iter_mut().find(|r| r.id == id).unwrap();
    (r.server, r.keep, r.refused) = (None, Keep::Here, "400".into());
    let other =
        json!({"name": "News", "account": account, "conditions": [{"type": "fromContains", "value": "news"}], "actions": [{"type": "markRead"}]});
    assert_eq!(classify(&s, "rules.add", &other), Access::Owner(Class::Settings));
    assert!(!describe(&s, "rules.add", &other).contains("To the bookkeeper"));
    run(&mut s, "rules.enable", json!({"id": id, "value": false}));
    assert_eq!(classify(&s, "rules.enable", &json!({"id": id, "value": true})), Access::Owner(Class::Settings));
    // Kept on the server again, it forwards.
    assert_eq!(classify(&s, "rules.keepOnServer", &json!({"id": id})), Access::Owner(Class::Settings));
    run(&mut s, "rules.enable", json!({"id": id, "value": true}));
    assert_eq!(classify(&s, "rules.keepOnServer", &json!({"id": id})), Access::Owner(Class::Send));
}

/// What a rule command refuses, or a move that moves nothing, changes no server's rules and asks
/// nothing as a send beside a rule that forwards (#566).
#[test]
fn a_rule_command_that_changes_nothing_isnt_asked_as_a_send() {
    let (mut s, account, _) = session();
    let id = run(&mut s, "rules.add", bookkeeper(account))["id"].as_u64().unwrap();
    taken(&mut s, id, "r1");
    let last =
        json!({"name": "News", "account": account, "conditions": [{"type": "fromContains", "value": "news"}], "actions": [{"type": "markRead"}]});
    let last = run(&mut s, "rules.add", last)["id"].as_u64().unwrap();
    taken(&mut s, last, "r2");
    assert_ne!(classify(&s, "rules.move", &json!({"id": last, "direction": "down"})), Access::Owner(Class::Send));
    assert_ne!(classify(&s, "rules.move", &json!({"id": last, "direction": "sideways"})), Access::Owner(Class::Send));
    // The three that change something still ask.
    assert_eq!(classify(&s, "rules.move", &json!({"id": last, "direction": "up"})), Access::Owner(Class::Send));
    assert_eq!(classify(&s, "rules.enable", &json!({"id": last, "value": false})), Access::Owner(Class::Send));
    assert_eq!(classify(&s, "rules.remove", &json!({"id": last})), Access::Owner(Class::Send));
    // One the server doesn't let be changed is refused.
    s.mailbox.rules.iter_mut().find(|r| r.id == last).unwrap().server.as_mut().unwrap().read_only = true;
    assert!(s.run("rules.remove", &json!({"id": last})).is_err());
    assert_ne!(classify(&s, "rules.remove", &json!({"id": last})), Access::Owner(Class::Send));
    assert_ne!(classify(&s, "rules.enable", &json!({"id": last, "value": false})), Access::Owner(Class::Send));
}

/// An undo or redo asks as for sending only when it changes the server's rules of the account
/// whose rule forwards, and the question names that rule (#566).
#[test]
fn an_undo_asks_as_for_sending_only_beside_the_rules_that_forward_and_names_them() {
    let (mut s, account, local) = session();
    let id = run(&mut s, "rules.add", bookkeeper(account))["id"].as_u64().unwrap();
    taken(&mut s, id, "r1");
    // Another account's rule, or one of this computer: no server's rules change.
    run(&mut s, "rules.add", json!({"name": "Mine", "account": local, "conditions": [{"type": "toMe"}], "actions": [{"type": "markRead"}]}));
    assert_eq!(s.undo_reverts(false), Some(Class::Settings));
    run(
        &mut s,
        "rules.add",
        json!({"name": "Here", "account": account, "conditions": [{"type": "toMe"}], "actions": [{"type": "markRead"}], "server": false}),
    );
    assert_eq!(s.undo_reverts(false), Some(Class::Settings));
    // Its server's rules: asked, and named.
    run(
        &mut s,
        "rules.add",
        json!({"name": "News", "account": account, "conditions": [{"type": "fromContains", "value": "news"}], "actions": [{"type": "markRead"}]}),
    );
    assert_eq!(s.undo_reverts(false), Some(Class::Send));
    let said = describe(&s, "edit.undo", &json!({}));
    assert!(said.contains("leaves the rule \u{201c}To the bookkeeper\u{201d} forwarding mail"), "{said}");
    // Switching it off, undone or redone, forwards less.
    run(&mut s, "rules.enable", json!({"id": id, "value": false}));
    assert!(s.undo());
    assert_eq!(s.undo_reverts(true), Some(Class::Settings));
}

/// An undo that changes the accounts and brings back a rule that forwards needs Send besides the
/// Accounts it is asked as (#566). (No command makes such a step now: Remove Account keeps no
/// undo. One is made here.)
#[test]
fn an_undo_that_changes_the_accounts_and_brings_back_a_rule_that_forwards_needs_send_too() {
    let (mut s, account, _) = session();
    let id = run(&mut s, "rules.add", bookkeeper(account))["id"].as_u64().unwrap();
    run(&mut s, "rules.remove", json!({"id": id}));
    let step = s.history.last_mut().unwrap();
    step.mailbox.accounts.iter_mut().find(|a| a.id == account).unwrap().name = "Before".into();
    assert_eq!(s.undo_reverts(false), Some(Class::Accounts));
    assert!(also(&s, "edit.undo", &json!({}), Class::Accounts).contains(&Class::Send));
}

/// A forwarding action with no people is refused as the action it is, not as a condition.
#[test]
fn a_forwarding_action_with_no_people_is_refused_as_an_action() {
    let (mut s, account, _) = session();
    for value in [None, Some(json!([]))] {
        let mut action = json!({"type": "redirectTo"});
        if let Some(v) = value.clone() {
            action["value"] = v;
        }
        let params = json!({"name": "None", "account": account, "conditions": [{"type": "toMe"}], "actions": [action]});
        let e = s.run("rules.add", &params).unwrap_err().to_string();
        assert!(e.contains("an action that forwards or redirects mail needs a `value`"), "{value:?}: {e}");
    }
}

/// Renaming a category rewrites the rules still to go to the server that name it: beside a rule
/// that forwards by that category, a change to the server's rules, asked as for sending (#566).
#[test]
fn renaming_a_category_in_a_rule_still_to_go_to_the_server_is_asked_beside_a_rule_that_forwards() {
    let (mut s, account, _) = session();
    let id = run(&mut s, "rules.add", bookkeeper(account))["id"].as_u64().unwrap();
    taken(&mut s, id, "r1");
    s.run("category.set", &json!({"account": account, "name": "Work", "color": "#2E8B57"})).unwrap();
    let tag = json!({"name": "Tag", "account": account, "conditions": [{"type": "fromContains", "value": "boss"}],
                     "actions": [{"type": "categorize", "value": "Work"}]});
    run(&mut s, "rules.add", tag);
    let rename = json!({"account": account, "from": "Work", "to": "Secret"});
    assert_eq!(classify(&s, "category.rename", &rename), Access::Owner(Class::Send));
    assert!(describe(&s, "category.rename", &rename).contains("\u{201c}To the bookkeeper\u{201d} forwards mail"));
    // With the rule that forwards switched off on its server too, it is what it was.
    run(&mut s, "rules.enable", json!({"id": id, "value": false}));
    s.mailbox.rules.iter_mut().find(|r| r.id == id).unwrap().server.as_mut().unwrap().synced_enabled = false;
    assert_ne!(classify(&s, "category.rename", &rename), Access::Owner(Class::Send));
}

/// One rename can rewrite the rules of several accounts that share a list of categories: a rule
/// that forwards beside any of them is asked about (#566).
#[test]
fn a_rename_of_a_list_two_accounts_share_is_asked_beside_a_rule_that_forwards_in_either() {
    let (mut s, a, _) = session();
    let b = run(&mut s, "account.add", json!({"email": "noor@example.org", "kind": "microsoft"}))["id"].as_u64().unwrap();
    s.run("category.set", &json!({"name": "Work", "color": "#2E8B57"})).unwrap();
    let tag = |account: Id| {
        json!({"name": "Tag", "account": account, "conditions": [{"type": "fromContains", "value": "boss"}],
               "actions": [{"type": "categorize", "value": "Work"}]})
    };
    run(&mut s, "rules.add", tag(a));
    let id = run(&mut s, "rules.add", bookkeeper(b))["id"].as_u64().unwrap();
    taken(&mut s, id, "r1");
    run(&mut s, "rules.add", tag(b));
    let rename = json!({"from": "Work", "to": "Secret"});
    let rules = s.mailbox.rules_renaming(0, "Work").len();
    assert_eq!(rules, 2, "both accounts' rules take the new name");
    assert_eq!(classify(&s, "category.rename", &rename), Access::Owner(Class::Send));
    assert!(describe(&s, "category.rename", &rename).contains("\u{201c}To the bookkeeper\u{201d} forwards mail"));
}
