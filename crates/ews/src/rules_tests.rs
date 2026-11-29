// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Rules kept on an Exchange server (#2110): the reader, the writer, and the job against the
//! strict stand-in, a rule made in Outlook with parts MailCraft doesn't know above all.

use std::sync::atomic::AtomicBool;

use mailcraft_model::remote_rules::{RemoteRule, RuleOp, RuleOpKind, RuleResult, RulesUpload};
use mailcraft_model::{Action, Condition, Importance};
use proptest::prelude::*;

use crate::soap::{MESSAGES, SOAP, TYPES};
use crate::standin::{AUTHORIZATION, Hostile, StandIn, block_on};
use crate::standin_rules::StoredRule;
use crate::*;

const URL: &str = "http://127.0.0.1:1/EWS/Exchange.asmx";
const OWNER: &str = "owner@example.org";
const INBOX_CHILD: &str = "AAMkAGV4YW1wbGUtb3JnL2V3cy1zdGFuZC1pbgAuAAAAAACq000009+Tk/Zm9sZGVyLWlkAAA=";

/// A rule made in Outlook, with parts MailCraft has no name for (a signed message, a forward as
/// an attachment, a reply with a template on the server).
const OUTLOOK_RULE: &str = "<t:DisplayName>Board papers</t:DisplayName><t:Priority>1</t:Priority><t:IsEnabled>true</t:IsEnabled>\
    <t:Conditions><t:ContainsSubjectStrings><t:String>board</t:String></t:ContainsSubjectStrings><t:IsSigned>true</t:IsSigned></t:Conditions>\
    <t:Actions><t:ForwardAsAttachmentToRecipients><t:Address><t:EmailAddress>clerk@example.org</t:EmailAddress></t:Address></t:ForwardAsAttachmentToRecipients>\
    <t:MoveToFolder><t:FolderId Id=\"AAMkAGV4YW1wbGUtb3JnL2V3cy1zdGFuZC1pbgAuAAAAAACq000009+Tk/Zm9sZGVyLWlkAAA=\" ChangeKey=\"AQAAAA==\"/></t:MoveToFolder></t:Actions>";

/// A rule MailCraft knows whole.
const KNOWN_RULE: &str = "<t:DisplayName>Newsletters</t:DisplayName><t:Priority>2</t:Priority><t:IsEnabled>false</t:IsEnabled>\
    <t:Conditions><t:FromAddresses><t:Address><t:EmailAddress>news@example.org</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType></t:Address></t:FromAddresses></t:Conditions>\
    <t:Exceptions><t:ContainsBodyStrings><t:String>urgent</t:String></t:ContainsBodyStrings></t:Exceptions>\
    <t:Actions><t:AssignCategories><t:String>Reading</t:String></t:AssignCategories><t:MarkAsRead>true</t:MarkAsRead><t:StopProcessingRules>true</t:StopProcessingRules></t:Actions>";

fn client() -> Client {
    Client::new(URL, Secret::new(AUTHORIZATION)).unwrap()
}

fn mailbox() -> StandIn {
    let standin = StandIn::new();
    {
        let mut state = standin.state();
        state.rules.rules = vec![
            StoredRule { id: "dCsAAABjzvA=".into(), inner: OUTLOOK_RULE.into() },
            StoredRule { id: "dCsAAABjzvB=".into(), inner: KNOWN_RULE.into() },
        ];
    }
    standin
}

fn job(standin: &StandIn, ops: Vec<RuleOp>, remove: bool) -> RulesRun {
    let upload = RulesUpload { account: 3, email: OWNER.into(), ops };
    let cancel = AtomicBool::new(false);
    block_on(crate::rules::rules(&client(), standin, OWNER, &upload, remove, &cancel, &mut |_| true)).unwrap()
}

/// Every reader of a rules answer, for the proptests of `hostile_tests`.
pub(crate) fn read_rules(reply: &Reply) {
    let Some(get) = GetInboxRules::new(OWNER) else { return };
    if let Ok(read) = get.answer(reply) {
        let _ = read.download();
        for rule in &read.rules {
            if let Some(e) = read.patched(&rule.id, Some(false), Some(3)) {
                let _ = e.write();
            }
            let _ = crate::rules::rule_element(rule).map(|e| e.write());
        }
    }
    if let Some(update) = UpdateInboxRules::delete(OWNER, "x") {
        let _ = update.answer(reply);
    }
}

#[test]
fn the_server_s_rules_are_read_with_what_is_not_known_named() {
    let standin = mailbox();
    let run = job(&standin, Vec::new(), false);
    assert!(run.error.is_none(), "{:?}", run.error);
    let download = run.download.unwrap();
    assert!(download.complete);
    let [outlook, known] = download.rules.as_slice() else { panic!("{:?}", download.rules.len()) };
    assert_eq!((outlook.id.as_str(), outlook.name.as_str(), outlook.sequence, outlook.enabled), ("dCsAAABjzvA=", "Board papers", 1, true));
    assert_eq!(outlook.conditions, vec![Condition::SubjectContains(vec!["board".into()])]);
    assert_eq!(outlook.move_to, INBOX_CHILD);
    assert_eq!(outlook.unknown, vec!["IsSigned".to_string(), "Actions.ForwardAsAttachmentToRecipients".to_string()]);
    assert_eq!(known.conditions, vec![Condition::From(vec!["news@example.org".into()])]);
    assert_eq!(known.exceptions, vec![Condition::BodyContains(vec!["urgent".into()])]);
    assert_eq!(known.actions, vec![Action::Categorize("Reading".into()), Action::MarkRead]);
    assert!(known.stop && !known.enabled && known.unknown.is_empty());
    assert!(standin.state().writes.is_empty());
}

#[test]
fn an_outlook_rule_with_unknown_parts_survives_a_change_of_another_rule_unchanged() {
    let standin = mailbox();
    // Switch the known rule on and move it first; delete nothing; make a new one.
    let made = RemoteRule {
        name: "From the shop".into(),
        sequence: 3,
        enabled: true,
        conditions: vec![Condition::FromContains(vec!["shop@example.org".into()])],
        actions: vec![Action::SetImportance(Importance::Low), Action::Delete],
        ..Default::default()
    };
    let ops = vec![
        RuleOp { kind: RuleOpKind::Update, rule: 11, id: "dCsAAABjzvB=".into(), enabled: Some(true), sequence: Some(1), ..Default::default() },
        RuleOp { kind: RuleOpKind::Create, rule: 12, body: Some(made), ..Default::default() },
    ];
    let run = job(&standin, ops, false);
    assert!(run.error.is_none(), "{:?}", run.error);
    let outcomes = &run.uploaded.outcomes;
    assert_eq!(outcomes.iter().map(|o| o.result).collect::<Vec<_>>(), [RuleResult::Done, RuleResult::Done]);
    // The made rule's id, which the server's answer doesn't give, is found by reading again.
    assert!(outcomes[1].id.starts_with("dCsAAAB"), "{:?}", outcomes[1]);
    let state = standin.state();
    // The Outlook rule is exactly as it was: never rewritten.
    assert_eq!(state.rules.rules[0], StoredRule { id: "dCsAAABjzvA=".into(), inner: OUTLOOK_RULE.into() });
    // The known rule kept all its parts; only IsEnabled and Priority changed.
    let changed = &state.rules.rules[1].inner;
    assert!(changed.contains("<t:IsEnabled>true</t:IsEnabled>") && changed.contains("<t:Priority>1</t:Priority>"), "{changed}");
    assert!(
        changed.contains("news@example.org") && changed.contains("<t:String>urgent</t:String>") && changed.contains("StopProcessingRules"),
        "{changed}"
    );
    let made = &state.rules.rules[2].inner;
    assert!(made.contains("<t:ContainsSenderStrings><t:String>shop@example.org</t:String></t:ContainsSenderStrings>"), "{made}");
    assert!(made.contains("<t:Delete>true</t:Delete><t:MarkImportance>Low</t:MarkImportance>"), "{made}");
    // One operation a request, by id.
    assert_eq!(state.writes.iter().filter(|w| *w == "UpdateInboxRules").count(), 2);
}

#[test]
fn switching_an_outlook_rule_keeps_every_part_of_it() {
    let standin = mailbox();
    let ops = vec![RuleOp { kind: RuleOpKind::Update, rule: 10, id: "dCsAAABjzvA=".into(), enabled: Some(false), ..Default::default() }];
    let run = job(&standin, ops, false);
    assert_eq!(run.uploaded.outcomes[0].result, RuleResult::Done, "{:?}", run.uploaded.outcomes);
    // Every part as it was, the switch alone changed (written as the stand-in writes what it is sent).
    let expected = crate::standin_rules::canonical(&OUTLOOK_RULE.replace("<t:IsEnabled>true</t:IsEnabled>", "<t:IsEnabled>false</t:IsEnabled>"));
    assert!(!expected.is_empty());
    assert_eq!(standin.state().rules.rules[0].inner, expected);
}

#[test]
fn outlook_s_own_copy_is_removed_only_on_the_owner_s_yes() {
    let standin = mailbox();
    standin.state().rules.outlook_copy = true;
    let ops = || vec![RuleOp { kind: RuleOpKind::Delete, rule: 11, id: "dCsAAABjzvB=".into(), ..Default::default() }];
    // Without the yes: nothing is sent, and it is said.
    let run = job(&standin, ops(), false);
    assert!(run.outlook_copy && run.uploaded.outcomes.is_empty());
    assert!(standin.state().writes.is_empty());
    assert!(!standin.state().requests.iter().any(|r| r.body.contains("RemoveOutlookRuleBlob")));
    // Reading alone needs no yes.
    let read = job(&standin, Vec::new(), false);
    assert!(!read.outlook_copy && read.download.is_some());
    // With it, the first change removes the copy, and only it says so.
    let run = job(&standin, ops(), true);
    assert_eq!(run.uploaded.outcomes[0].result, RuleResult::Done);
    let state = standin.state();
    assert!(!state.rules.outlook_copy && state.rules.rules.len() == 1);
    assert_eq!(state.requests.iter().filter(|r| r.body.contains("RemoveOutlookRuleBlob")).count(), 1);
}

#[test]
fn a_server_that_refuses_for_outlook_s_copy_is_asked_about_never_overridden() {
    // The read says there is none, the change says there is.
    let standin = mailbox();
    standin.state().rules.outlook_copy_hidden = true;
    let ops = vec![RuleOp { kind: RuleOpKind::Delete, rule: 11, id: "dCsAAABjzvB=".into(), ..Default::default() }];
    let run = job(&standin, ops, false);
    assert!(run.outlook_copy);
    assert_eq!(run.uploaded.outcomes[0].result, RuleResult::Failed);
    assert!(!standin.state().requests.iter().any(|r| r.body.contains("RemoveOutlookRuleBlob")));
}

#[test]
fn a_rule_gone_from_the_server_and_a_refusal_are_said() {
    let standin = mailbox();
    let ops = vec![
        RuleOp { kind: RuleOpKind::Delete, rule: 9, id: "dCsAAABgone=".into(), ..Default::default() },
        RuleOp { kind: RuleOpKind::Update, rule: 9, id: "dCsAAABgone=".into(), enabled: Some(true), ..Default::default() },
    ];
    let run = job(&standin, ops, false);
    assert_eq!(run.uploaded.outcomes.iter().map(|o| o.result).collect::<Vec<_>>(), [RuleResult::Gone, RuleResult::Gone]);
    assert!(standin.state().writes.is_empty());
    let standin = mailbox();
    standin.state().rules.denies = true;
    let run = job(&standin, vec![RuleOp { kind: RuleOpKind::Delete, rule: 11, id: "dCsAAABjzvB=".into(), ..Default::default() }], false);
    assert_eq!(run.uploaded.outcomes[0].result, RuleResult::Denied);
    // What can't be made on the server is refused before anything is sent.
    let standin = mailbox();
    let flagging = RemoteRule { name: "Flag".into(), conditions: vec![Condition::HasAttachment], actions: vec![Action::Flag], ..Default::default() };
    let run = job(&standin, vec![RuleOp { kind: RuleOpKind::Create, rule: 5, body: Some(flagging), ..Default::default() }], false);
    assert_eq!(run.uploaded.outcomes[0].result, RuleResult::Refused);
    assert!(standin.state().writes.is_empty());
}

#[test]
fn a_rule_the_server_won_t_let_be_changed_is_read_only_and_never_written() {
    let standin = mailbox();
    standin.state().rules.rules[0].inner =
        OUTLOOK_RULE.replace("<t:IsEnabled>true</t:IsEnabled>", "<t:IsEnabled>true</t:IsEnabled><t:IsNotSupported>true</t:IsNotSupported>");
    let run = job(
        &standin,
        vec![RuleOp { kind: RuleOpKind::Update, rule: 10, id: "dCsAAABjzvA=".into(), enabled: Some(false), ..Default::default() }],
        false,
    );
    assert!(run.download.as_ref().unwrap().rules[0].read_only);
    assert_eq!(run.uploaded.outcomes[0].result, RuleResult::Refused);
    assert!(standin.state().writes.is_empty());
}

#[test]
fn hostile_answers_are_errors_never_rules() {
    for how in [Hostile::Dtd, Hostile::CutShort, Hostile::NotXml, Hostile::Deep, Hostile::Huge, Hostile::Fault] {
        let standin = mailbox();
        standin.state().hostile = Some(how);
        let run = job(&standin, vec![RuleOp { kind: RuleOpKind::Delete, rule: 11, id: "dCsAAABjzvB=".into(), ..Default::default() }], false);
        assert!(run.download.is_none() && run.error.is_some() && run.uploaded.outcomes.is_empty(), "{how:?}");
        assert!(standin.state().writes.is_empty(), "{how:?}");
    }
}

#[test]
fn a_rule_too_long_to_read_whole_is_never_written_back() {
    let standin = mailbox();
    let long = "w".repeat(9_000);
    standin.state().rules.rules[1].inner = KNOWN_RULE.replace("urgent", &long);
    let run = job(
        &standin,
        vec![RuleOp { kind: RuleOpKind::Update, rule: 11, id: "dCsAAABjzvB=".into(), enabled: Some(true), ..Default::default() }],
        false,
    );
    assert_eq!(run.uploaded.outcomes[0].result, RuleResult::Refused);
    assert!(!run.download.unwrap().rules[1].unknown.is_empty());
    assert!(standin.state().writes.is_empty());
}

#[test]
fn the_requests_are_the_schema_s() {
    let delete = UpdateInboxRules::delete(OWNER, "dCsAAABjzvB=").unwrap().element().write();
    assert_eq!(
        delete,
        "<m:UpdateInboxRules><m:MailboxSmtpAddress>owner@example.org</m:MailboxSmtpAddress><m:Operations><t:DeleteRuleOperation><t:RuleId>dCsAAABjzvB=</t:RuleId></t:DeleteRuleOperation></m:Operations></m:UpdateInboxRules>"
    );
    let removing = UpdateInboxRules::delete(OWNER, "dCsAAABjzvB=").unwrap().removing_outlook_copy().element().write();
    assert!(removing.contains("</m:MailboxSmtpAddress><m:RemoveOutlookRuleBlob>true</m:RemoveOutlookRuleBlob><m:Operations>"));
    assert!(UpdateInboxRules::delete(OWNER, "a b").is_none());
    assert!(GetInboxRules::new("nobody").is_none());
    let get = GetInboxRules::new(OWNER).unwrap().element().write();
    assert_eq!(get, "<m:GetInboxRules><m:MailboxSmtpAddress>owner@example.org</m:MailboxSmtpAddress></m:GetInboxRules>");
}

#[test]
fn a_validation_error_names_its_code() {
    let body = format!(
        "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"{SOAP}\"><s:Body><UpdateInboxRulesResponse ResponseClass=\"Error\" xmlns=\"{MESSAGES}\">\
         <MessageText>Validation error occurred during rule operation execution.</MessageText><ResponseCode>ErrorInboxRulesValidationError</ResponseCode>\
         <RuleOperationErrors><RuleOperationError xmlns=\"{TYPES}\"><OperationIndex>0</OperationIndex><ValidationErrors><Error><FieldURI>RuleId</FieldURI>\
         <ErrorCode>CreateWithRuleId</ErrorCode><ErrorMessage>No.</ErrorMessage><FieldValue>x</FieldValue></Error></ValidationErrors></RuleOperationError>\
         </RuleOperationErrors></UpdateInboxRulesResponse></s:Body></s:Envelope>"
    );
    let reply = Reply::judge(&HttpResponse::new(200, body.into_bytes()), 1 << 20).unwrap();
    let (error, code) = UpdateInboxRules::delete(OWNER, "x").unwrap().answer(&reply).unwrap_err();
    assert_eq!(code, "CreateWithRuleId");
    assert!(matches!(error, Error::Server(_)));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn any_rules_answer_is_never_a_panic(
        name in "\\PC{0,40}",
        part in "[A-Za-z]{1,30}",
        text in "\\PC{0,60}",
        priority in "\\PC{0,8}",
    ) {
        let escape = crate::xml::escape;
        let body = format!(
            "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"{SOAP}\"><s:Body><GetInboxRulesResponse ResponseClass=\"Success\" xmlns=\"{MESSAGES}\">\
             <ResponseCode>NoError</ResponseCode><OutlookRuleBlobExists>false</OutlookRuleBlobExists><InboxRules><Rule xmlns=\"{TYPES}\"><RuleId>r1</RuleId>\
             <DisplayName>{}</DisplayName><Priority>{}</Priority><IsEnabled>true</IsEnabled><Conditions><{part}>{}</{part}></Conditions>\
             <Actions><{part}><String>{}</String></{part}></Actions></Rule></InboxRules></GetInboxRulesResponse></s:Body></s:Envelope>",
            escape(&name), escape(&priority), escape(&text), escape(&text)
        );
        if let Ok(reply) = Reply::judge(&HttpResponse::new(200, body.into_bytes()), 1 << 20) {
            read_rules(&reply);
        }
    }
}
