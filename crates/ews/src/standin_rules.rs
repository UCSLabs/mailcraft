// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The stand-in's Inbox rules (#2110): `GetInboxRules` and `UpdateInboxRules` over
//! [`State::rules`], held to [MS-OXWSRULES]: the `MailboxSmtpAddress` of the account itself, the
//! children of `UpdateInboxRules` and of a `Rule` in the schema's order, a `CreateRuleOperation`
//! without a `RuleId` (`CreateWithRuleId`), a `SetRuleOperation` and a `DeleteRuleOperation` for a
//! rule there is (`RuleNotFound`), and a rule made in Outlook (`IsNotSupported`) not changed
//! through the service. While the mailbox holds Outlook's own copy of the rules, a change is
//! refused (`ErrorOutlookRuleBlobExists`) unless the request removes it (`RemoveOutlookRuleBlob`).
//!
//! A rule is kept as the XML it was given (or set up with), so that a test can tell that a rule it
//! didn't change was written back as it was.

use crate::soap::{MESSAGES, TYPES};
use crate::standin::{Check, Refusal, State, envelope, invalid};
use crate::xml::{Node, escape};

/// One rule the stand-in's mailbox has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredRule {
    pub id: String,
    /// The `t:Rule`'s children but the `RuleId`, as XML in the types' namespace with the prefix
    /// `t:` (`<t:DisplayName>…</t:DisplayName><t:Priority>1</t:Priority>…`).
    pub inner: String,
}

/// The rules of the stand-in's mailbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rules {
    pub owner: String,
    pub rules: Vec<StoredRule>,
    /// Outlook's own copy of the rules is there (`OutlookRuleBlobExists`).
    pub outlook_copy: bool,
    /// Outlook's copy is there but `GetInboxRules` doesn't say so (a server that tells only when a
    /// change is made).
    pub outlook_copy_hidden: bool,
    /// Changes are refused with `ErrorAccessDenied`.
    pub denies: bool,
    /// The next id handed out.
    pub next: u32,
}

impl Default for Rules {
    fn default() -> Self {
        Self { owner: "owner@example.org".into(), rules: Vec::new(), outlook_copy: false, outlook_copy_hidden: false, denies: false, next: 1 }
    }
}

/// The operations this module answers.
pub const HANDLED: &[&str] = &["GetInboxRules", "UpdateInboxRules"];

/// The children of a `Rule`, in the schema's order.
const RULE: [&str; 9] = ["RuleId", "DisplayName", "Priority", "IsEnabled", "IsNotSupported", "IsInError", "Conditions", "Exceptions", "Actions"];

type Answer = Result<(u16, String, String), Refusal>;

fn answer(operation: &str, class: &str, code: &str, inner: &str) -> String {
    let text = if class == "Error" { "<m:MessageText>The request was refused.</m:MessageText>" } else { "" };
    envelope(&format!(
        "<m:{operation}Response ResponseClass=\"{class}\" xmlns:m=\"{MESSAGES}\" xmlns:t=\"{TYPES}\">{text}<m:ResponseCode>{code}</m:ResponseCode>{inner}</m:{operation}Response>"
    ))
}

fn validation(code: &str, field: &str) -> String {
    format!(
        "<m:RuleOperationErrors><t:RuleOperationError><t:OperationIndex>0</t:OperationIndex><t:ValidationErrors><t:Error>\
         <t:FieldURI>{field}</t:FieldURI><t:ErrorCode>{code}</t:ErrorCode><t:ErrorMessage>No.</t:ErrorMessage><t:FieldValue/></t:Error>\
         </t:ValidationErrors></t:RuleOperationError></m:RuleOperationErrors>"
    )
}

/// One busy answer by itself, as these operations answer (the answer is its own message).
pub(crate) fn busy_answer(operation: &str, code: &str, inner: &str, back_off: u64) -> String {
    envelope(&format!(
        "<m:{operation}Response ResponseClass=\"Error\" xmlns:m=\"{MESSAGES}\" xmlns:t=\"{TYPES}\"><m:MessageText>The server cannot service this request right now.</m:MessageText>\
         <m:ResponseCode>{code}</m:ResponseCode><m:DescriptiveLinkKey>0</m:DescriptiveLinkKey><m:MessageXml>{inner}<t:Value Name=\"BackOffMilliseconds\">{back_off}</t:Value></m:MessageXml>\
         </m:{operation}Response>"
    ))
}

/// `node` written again as XML in the types' namespace (`t:`), as the stand-in keeps a rule.
fn xml_of(node: &Node) -> String {
    let mut out = format!("<t:{}", node.name);
    for (name, value) in &node.attributes {
        out.push_str(&format!(" {name}=\"{}\"", escape(value)));
    }
    out.push('>');
    if node.children.is_empty() {
        out.push_str(&escape(&node.text));
    }
    for child in &node.children {
        out.push_str(&xml_of(child));
    }
    out.push_str(&format!("</t:{}>", node.name));
    out
}

/// `inner` (a rule's children, as [`StoredRule::inner`] holds them) as the stand-in writes a rule
/// it was sent: for a test that compares what was written back with what was there.
pub fn canonical(inner: &str) -> String {
    let doc = format!("<t:Rule xmlns:t=\"{TYPES}\">{inner}</t:Rule>");
    crate::xml::parse(doc.as_bytes()).map(|rule| rule.children.iter().filter(|c| c.name != "RuleId").map(xml_of).collect()).unwrap_or_default()
}

impl State {
    pub(crate) fn inbox_rules(&mut self, name: &str, operation: &Node) -> Answer {
        if name == "GetInboxRules" { self.get_rules(operation) } else { self.update_rules(operation) }
    }

    fn rules_owner(&self, node: Option<&Node>) -> Result<(), Refusal> {
        // (Left out, it is the account's own.)
        let Some(node) = node else { return Ok(()) };
        Check::no_children(node)?;
        if node.text.trim().eq_ignore_ascii_case(self.rules.owner.trim()) {
            Ok(())
        } else {
            Err(Refusal { code: "ErrorAccessDenied", why: "Not the mailbox's owner.".into() })
        }
    }

    fn get_rules(&self, operation: &Node) -> Answer {
        Check::is(operation, MESSAGES, "GetInboxRules", &[])?;
        let parts = Check::children(operation, MESSAGES, &["MailboxSmtpAddress"])?;
        self.rules_owner(parts.first().copied().flatten())?;
        let rules: String = self.rules.rules.iter().map(|r| format!("<t:Rule><t:RuleId>{}</t:RuleId>{}</t:Rule>", escape(&r.id), r.inner)).collect();
        let inner = format!("<m:OutlookRuleBlobExists>{}</m:OutlookRuleBlobExists><m:InboxRules>{rules}</m:InboxRules>", self.rules.outlook_copy);
        Ok((200, "NoError".into(), answer("GetInboxRules", "Success", "NoError", &inner)))
    }

    /// A `Rule` of a request, held to the schema: its id (when it has one) and the rest as kept.
    fn rule_of(rule: &Node) -> Result<(Option<String>, String), Refusal> {
        Check::is(rule, TYPES, "Rule", &[])?;
        let parts = Check::children(rule, TYPES, &RULE)?;
        for required in [1usize, 2, 3] {
            Check::required(rule, parts.get(required).copied().flatten(), RULE.get(required).copied().unwrap_or_default())?;
        }
        let enabled = parts.get(3).copied().flatten().map(|n| n.text.trim().to_owned()).unwrap_or_default();
        if !["true", "false", "1", "0"].contains(&enabled.as_str()) {
            return Err(invalid("IsEnabled is an xs:boolean"));
        }
        if parts.get(2).copied().flatten().and_then(|n| n.text.trim().parse::<i32>().ok()).is_none_or(|p| p < 1) {
            return Err(invalid("Priority is a whole number from 1"));
        }
        let id = parts.first().copied().flatten().map(|n| n.text.trim().to_owned());
        let inner: String = rule.children.iter().filter(|c| c.name != "RuleId" && c.name != "IsInError").map(xml_of).collect();
        Ok((id, inner))
    }

    fn update_rules(&mut self, operation: &Node) -> Answer {
        const OP: &str = "UpdateInboxRules";
        Check::is(operation, MESSAGES, OP, &[])?;
        let parts = Check::children(operation, MESSAGES, &["MailboxSmtpAddress", "RemoveOutlookRuleBlob", "Operations"])?;
        self.rules_owner(parts.first().copied().flatten())?;
        let remove = parts.get(1).copied().flatten().is_some_and(|n| matches!(n.text.trim(), "true" | "1"));
        let operations = Check::required(operation, parts.get(2).copied().flatten(), "Operations")?;
        Check::no_text(operations)?;
        if operations.children.is_empty() {
            return Err(invalid("Operations holds at least one operation"));
        }
        if self.rules.denies {
            return Ok((200, "ErrorAccessDenied".into(), answer(OP, "Error", "ErrorAccessDenied", "")));
        }
        if (self.rules.outlook_copy || self.rules.outlook_copy_hidden) && !remove {
            return Ok((200, "ErrorOutlookRuleBlobExists".into(), answer(OP, "Error", "ErrorOutlookRuleBlobExists", "")));
        }
        let mut rules = self.rules.rules.clone();
        let mut next = self.rules.next;
        for one in &operations.children {
            let refused = |code: &str, field: &str| {
                Ok((
                    200,
                    "ErrorInboxRulesValidationError".to_string(),
                    answer(OP, "Error", "ErrorInboxRulesValidationError", &validation(code, field)),
                ))
            };
            if *one.namespace != *TYPES {
                return Err(invalid(format!("Operations has no place for {}", one.name)));
            }
            match one.name.as_str() {
                "CreateRuleOperation" | "SetRuleOperation" => {
                    Check::is(one, TYPES, &one.name, &[])?;
                    let inside = Check::children(one, TYPES, &["Rule"])?;
                    let (id, inner) = Self::rule_of(Check::required(one, inside.first().copied().flatten(), "Rule")?)?;
                    if one.name == "CreateRuleOperation" {
                        if id.is_some() {
                            return refused("CreateWithRuleId", "RuleId");
                        }
                        let id = format!("dCsAAAB{next:05}=");
                        next = next.saturating_add(1);
                        rules.push(StoredRule { id, inner });
                    } else {
                        let Some(id) = id else { return refused("MissingParameter", "RuleId") };
                        let Some(had) = rules.iter_mut().find(|r| r.id == id) else { return refused("RuleNotFound", "RuleId") };
                        if had.inner.contains("<t:IsNotSupported>true</t:IsNotSupported>") {
                            return refused("RuleNotSupported", "IsNotSupported");
                        }
                        had.inner = inner;
                    }
                }
                "DeleteRuleOperation" => {
                    Check::is(one, TYPES, "DeleteRuleOperation", &[])?;
                    let inside = Check::children(one, TYPES, &["RuleId"])?;
                    let id = Check::required(one, inside.first().copied().flatten(), "RuleId")?.text.trim().to_owned();
                    let Some(at) = rules.iter().position(|r| r.id == id) else { return refused("RuleNotFound", "RuleId") };
                    rules.remove(at);
                }
                other => return Err(invalid(format!("Operations has no place for {other}"))),
            }
        }
        self.rules.rules = rules;
        self.rules.next = next;
        if remove {
            self.rules.outlook_copy = false;
            self.rules.outlook_copy_hidden = false;
        }
        Ok((200, "NoError".into(), answer(OP, "Success", "NoError", "")))
    }
}
