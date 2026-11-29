// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Rules kept on an Exchange server (#2110): the operations `GetInboxRules` and
//! `UpdateInboxRules` of [MS-OXWSRULES], for the mailbox of the account itself.
//!
//! **Reading.** The server's rules are read whole into the model's [`RemoteRule`], the same as a
//! Microsoft account's (so the engine's merge, `mailcraft_engine::cmd::rules_remote`, serves both):
//! each condition, exception and action MailCraft knows becomes its own; any other is named among
//! the rule's parts this version doesn't know ([`RemoteRule::unknown`], by the schema's name), so
//! the rule is shown, run nowhere here, and never made again from what was kept of it. A rule the
//! server says can't be changed through the service (`IsNotSupported`, one Outlook made with
//! parts of its own) is read-only.
//!
//! **Writing** goes by `RuleId`, one operation a request, so that what the server made of each is
//! known: a rule made here (`CreateRuleOperation`, whole, from what MailCraft knows), deleted
//! (`DeleteRuleOperation`), or switched on or off or moved (`SetRuleOperation`). The schema's
//! `SetRuleOperation` replaces the whole rule, so a switch or a move is made on the server's own
//! copy of the rule, read just before, with only `IsEnabled` or `Priority` changed and everything
//! else written back as the server gave it ([`ServerRules::patched`]): a rule made in Outlook keeps
//! its parts, known here or not. One that couldn't be read whole is never written back.
//!
//! **Outlook's own copy.** A mailbox Outlook has kept rules in may hold them a second time, in a
//! form of Outlook's own (`OutlookRuleBlobExists`). The service changes rules only if that copy is
//! removed (`RemoveOutlookRuleBlob`), and Outlook then loses what only that copy had (rules that run
//! on its computer alone). That is the owner's call and nobody else's: an [`UpdateInboxRules`] asks
//! for it only when made with the owner's yes ([`UpdateInboxRules::removing_outlook_copy`]), and
//! without it the change is refused here, before anything is sent ([`RulesRun::outlook_copy`]).
//!
//! Everything a server sends is hostile: the list is capped ([`MAX_SERVER_RULES`]), an entry that
//! is no rule is skipped (and the read is then not whole), and [`RemoteRule::tidy`] cuts the rest
//! to size.

use std::sync::atomic::{AtomicBool, Ordering};

use mailcraft_model::remote_rules::{
    MAX_RULE_OPS, MAX_SERVER_RULES, RemoteRule, RuleOp, RuleOpKind, RuleOutcome, RuleResult, RulesDownload, RulesUpload, RulesUploaded,
};
use mailcraft_model::{Action, Condition, Importance, Sensitivity};

use crate::client::Client;
use crate::error::{Error, ResponseClass, ResponseCode};
use crate::http::{HttpExchange, TransportError};
use crate::oof::ask;
use crate::reply::{Message, Reply};
use crate::soap::{Element, MESSAGES, TYPES};
use crate::xml::Node;

/// The longest rule id or folder id taken.
const MAX_ID: usize = 1024;
/// The longest address a mailbox is named by.
const MAX_ADDRESS: usize = 254;
/// How often a busy server is asked again, at most, for one request.
const BUSY_TRIES: u32 = 2;
/// The largest size a rule's size range is written with (`xs:int`, in kilobytes).
const MAX_SIZE: u64 = 2_147_483_647;
/// How deep a rule may nest to be written back (the schema's go four deep).
const MAX_WRITE_DEPTH: usize = 12;

/// The server's rules, read whole or not, with each one's own XML for writing it back.
#[derive(Default)]
pub struct ServerRules {
    /// The rules as the model has them, in the server's order.
    pub rules: Vec<RemoteRule>,
    /// Every rule of the answer was read.
    pub complete: bool,
    /// The mailbox holds Outlook's own copy of its rules (`OutlookRuleBlobExists`).
    pub outlook_copy: bool,
    /// Each rule's element as the server wrote it, by id.
    raw: Vec<(String, Node)>,
}

impl std::fmt::Debug for ServerRules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerRules")
            .field("rules", &self.rules.len())
            .field("complete", &self.complete)
            .field("outlook_copy", &self.outlook_copy)
            .finish()
    }
}

impl ServerRules {
    /// The rule `id` as the server has it, with `enabled` and `priority` changed where given:
    /// the element for a `SetRuleOperation`. None when the server has no such rule, when it can't
    /// be changed through the service, or when anything of it couldn't be read whole (a text cut,
    /// an element of another namespace): writing it back would change what the owner didn't.
    pub fn patched(&self, id: &str, enabled: Option<bool>, priority: Option<i32>) -> Option<Element> {
        let (_, node) = self.raw.iter().find(|(had, _)| had == id)?;
        if node.child_in(TYPES, "IsNotSupported").is_some_and(|n| is_true(&n.text)) {
            return None;
        }
        node.child_in(TYPES, "IsEnabled")?;
        node.child_in(TYPES, "Priority")?;
        let mut element = Element::new("t:Rule");
        for child in &node.children {
            let written = match child.name.as_str() {
                "IsEnabled" if *child.namespace == *TYPES && enabled.is_some() => {
                    Element::new("t:IsEnabled").text(if enabled == Some(true) { "true" } else { "false" })
                }
                "Priority" if *child.namespace == *TYPES && priority.is_some() => {
                    Element::new("t:Priority").text(&priority.unwrap_or(1).max(1).to_string())
                }
                // (What the server says of the rule, not a part of it.)
                "IsInError" | "IsNotSupported" if *child.namespace == *TYPES => continue,
                _ => written_back(child, 0)?,
            };
            element = element.child(written);
        }
        Some(element)
    }

    /// As the engine takes it in (`sync.applyRules`).
    pub fn download(&self) -> RulesDownload {
        RulesDownload { complete: self.complete, rules: self.rules.clone(), ..Default::default() }
    }
}

/// `node` as it was read, for writing back; None when anything of it wasn't read whole.
fn written_back(node: &Node, depth: usize) -> Option<Element> {
    if depth > MAX_WRITE_DEPTH || node.text_cut || node.name.is_empty() || *node.namespace != *TYPES {
        return None;
    }
    let mut element = Element::new(&format!("t:{}", node.name));
    for (name, value) in &node.attributes {
        element = element.attr(name, value);
    }
    if node.children.is_empty() {
        return Some(element.text(&node.text));
    }
    if !node.text.trim().is_empty() {
        return None;
    }
    for child in &node.children {
        element = element.child(written_back(child, depth.saturating_add(1))?);
    }
    Some(element)
}

/// The request `GetInboxRules` for the mailbox of one address.
#[derive(Clone, PartialEq, Eq)]
pub struct GetInboxRules {
    address: String,
}

impl std::fmt::Debug for GetInboxRules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GetInboxRules(..)")
    }
}

impl GetInboxRules {
    /// For the mailbox of `address`; None when it is no address.
    pub fn new(address: &str) -> Option<Self> {
        address_of(address).map(|address| Self { address })
    }

    /// The operation: `m:GetInboxRules` with the `m:MailboxSmtpAddress`.
    pub fn element(&self) -> Element {
        Element::new("m:GetInboxRules").child(Element::new("m:MailboxSmtpAddress").text(&self.address))
    }

    /// The rules of the answer. A refusal is [`Error::Server`] (or [`Error::Busy`]).
    pub fn answer(&self, reply: &Reply) -> Result<ServerRules, Error> {
        let response = reply.response("GetInboxRules").ok_or(Error::Unexpected)?;
        let message = Message::read(response)?;
        if message.class() == ResponseClass::Error {
            message.ok()?;
        }
        let mut out = ServerRules {
            outlook_copy: response.child_in(MESSAGES, "OutlookRuleBlobExists").is_some_and(|n| is_true(&n.text)),
            complete: true,
            ..Default::default()
        };
        let Some(list) = response.child_in(MESSAGES, "InboxRules") else { return Ok(out) };
        for node in list.children.iter().filter(|n| n.is(TYPES, "Rule")) {
            if out.rules.len() >= MAX_SERVER_RULES {
                out.complete = false;
                break;
            }
            match rule_of(node) {
                Some(rule) if !out.rules.iter().any(|had| had.id == rule.id) => {
                    out.raw.push((rule.id.clone(), node.clone()));
                    out.rules.push(rule);
                }
                Some(_) => {}
                None => out.complete = false,
            }
        }
        Ok(out)
    }
}

fn is_true(text: &str) -> bool {
    matches!(text.trim(), "true" | "1")
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= MAX_ID && !id.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// The words of an `ArrayOfStringsType`; none when it holds none, or one that couldn't be read.
fn words_of(node: &Node) -> Option<Vec<String>> {
    let mut words = Vec::new();
    for child in &node.children {
        if !child.is(TYPES, "String") || child.text_cut {
            return None;
        }
        words.push(child.text.clone());
    }
    (!words.is_empty()).then_some(words)
}

/// The addresses of an `ArrayOfEmailAddressesType`, each by its address alone; none when one has
/// none, or one that isn't an Internet address (an Exchange organisation's own, `/o=…/cn=…`).
fn addresses_of(node: &Node) -> Option<Vec<String>> {
    let mut addresses = Vec::new();
    for child in &node.children {
        if !child.is(TYPES, "Address") {
            return None;
        }
        let routing = child.child_in(TYPES, "RoutingType").map_or("SMTP", |n| n.text.trim());
        let address = child.child_in(TYPES, "EmailAddress").map(|n| n.text.trim().to_string())?;
        if !routing.eq_ignore_ascii_case("SMTP")
            || address.chars().count() > mailcraft_model::MAX_ADDRESS
            || !mailcraft_model::search::is_address(&address)
        {
            return None;
        }
        addresses.push(address);
    }
    (!addresses.is_empty()).then_some(addresses)
}

/// A condition of the schema's name, when this version knows it whole.
fn condition_of(node: &Node) -> Option<Condition> {
    let yes = node.children.is_empty() && is_true(&node.text);
    match node.name.as_str() {
        "ContainsSenderStrings" => words_of(node).map(Condition::FromContains),
        "ContainsRecipientStrings" => words_of(node).map(Condition::ToContains),
        "ContainsSubjectStrings" => words_of(node).map(Condition::SubjectContains),
        "ContainsBodyStrings" => words_of(node).map(Condition::BodyContains),
        "ContainsSubjectOrBodyStrings" => words_of(node).map(Condition::SubjectOrBodyContains),
        "ContainsHeaderStrings" => words_of(node).map(Condition::HeaderContains),
        "Categories" => words_of(node).map(Condition::Category),
        "FromAddresses" => addresses_of(node).map(Condition::From),
        "SentToAddresses" => addresses_of(node).map(Condition::SentTo),
        "HasAttachments" if yes => Some(Condition::HasAttachment),
        "Importance" => Importance::parse(&node.text).map(Condition::Importance),
        "Sensitivity" => Sensitivity::parse(&node.text).map(Condition::Sensitivity),
        "WithinSizeRange" => {
            let size = |name: &str| node.child_in(TYPES, name).and_then(|n| n.text.trim().parse::<u64>().ok());
            match (size("MinimumSize"), size("MaximumSize")) {
                (Some(min), Some(max)) if min <= max => Some(Condition::SizeBetween { min, max }),
                _ => None,
            }
        }
        "IsMeetingRequest" if yes => Some(Condition::MeetingRequest),
        "IsAutomaticReply" if yes => Some(Condition::AutomaticReply),
        "SentOnlyToMe" if yes => Some(Condition::SentOnlyToMe),
        "SentToMe" if yes => Some(Condition::ToMe),
        "SentCcMe" if yes => Some(Condition::CcMe),
        "SentToOrCcMe" if yes => Some(Condition::ToOrCcMe),
        "NotSentToMe" if yes => Some(Condition::NotToMe),
        _ => None,
    }
}

/// Whether a part says anything: `false` for a flag that is off, nothing for an empty list.
fn said(node: &Node) -> bool {
    if node.children.is_empty() {
        let text = node.text.trim();
        !(text.is_empty() || text == "false" || text == "0") || node.text_cut
    } else {
        true
    }
}

/// The conditions of `Conditions` or `Exceptions`, with the names of those this version doesn't
/// know, each after `prefix`.
fn conditions_of(node: Option<&Node>, prefix: &str, unknown: &mut Vec<String>) -> Vec<Condition> {
    let mut conditions = Vec::new();
    for part in node.map_or(&[][..], |n| n.children.as_slice()).iter().filter(|n| said(n)) {
        match condition_of(part).filter(|_| *part.namespace == *TYPES) {
            Some(c) => conditions.push(c),
            None => unknown.push(format!("{prefix}{}", part.name)),
        }
    }
    conditions
}

/// The folder a `TargetFolderIdType` names, by its id.
fn folder_of(node: &Node) -> Option<String> {
    let [one] = node.children.as_slice() else { return None };
    if !one.is(TYPES, "FolderId") {
        return None;
    }
    one.attribute("Id").map(str::trim).filter(|id| valid_id(id)).map(str::to_string)
}

fn rule_of(node: &Node) -> Option<RemoteRule> {
    let id = node.child_in(TYPES, "RuleId").map(|n| n.text.trim().to_string()).filter(|id| valid_id(id))?;
    let flag = |name: &str| node.child_in(TYPES, name).is_some_and(|n| is_true(&n.text));
    let mut rule = RemoteRule {
        id,
        name: node.child_in(TYPES, "DisplayName").map(|n| n.text.clone()).unwrap_or_default(),
        sequence: node.child_in(TYPES, "Priority").and_then(|n| n.text.trim().parse::<i32>().ok()).unwrap_or(0),
        enabled: flag("IsEnabled"),
        read_only: flag("IsNotSupported"),
        error: flag("IsInError"),
        ..Default::default()
    };
    rule.conditions = conditions_of(node.child_in(TYPES, "Conditions"), "", &mut rule.unknown);
    // A rule of the server without conditions acts on every message: not one a rule here is.
    if rule.conditions.is_empty() && rule.unknown.is_empty() {
        rule.unknown.push("Conditions".into());
    }
    rule.exceptions = conditions_of(node.child_in(TYPES, "Exceptions"), "Exceptions.", &mut rule.unknown);
    let actions = node.child_in(TYPES, "Actions").map_or(&[][..], |n| n.children.as_slice());
    for part in actions.iter().filter(|n| said(n)) {
        let yes = part.children.is_empty() && is_true(&part.text);
        let known = *part.namespace == *TYPES
            && match part.name.as_str() {
                "AssignCategories" => match words_of(part) {
                    Some(names) => {
                        rule.actions.extend(names.into_iter().map(Action::Categorize));
                        true
                    }
                    None => false,
                },
                "MarkAsRead" if yes => {
                    rule.actions.push(Action::MarkRead);
                    true
                }
                "MarkImportance" => Importance::parse(&part.text).map(|i| rule.actions.push(Action::SetImportance(i))).is_some(),
                // (To Deleted Items: `PermanentDelete` is another part, not known here.)
                "Delete" if yes => {
                    rule.actions.push(Action::Delete);
                    true
                }
                "MoveToFolder" => folder_of(part).map(|f| rule.move_to = f).is_some(),
                "CopyToFolder" => folder_of(part).map(|f| rule.copy_to = f).is_some(),
                "StopProcessingRules" if yes => {
                    rule.stop = true;
                    true
                }
                _ => false,
            };
        if !known {
            rule.unknown.push(format!("Actions.{}", part.name));
        }
    }
    rule.tidy();
    Some(rule)
}

/// A condition as the schema writes it, or why the server has no such condition.
fn predicate(condition: &Condition) -> Result<(&'static str, Element), &'static str> {
    fn strings(name: &'static str, words: &[String]) -> (&'static str, Element) {
        let mut e = Element::new(&format!("t:{name}"));
        for w in words {
            e = e.child(Element::new("t:String").text(w));
        }
        (name, e)
    }
    fn people(name: &'static str, list: &[String]) -> (&'static str, Element) {
        let mut e = Element::new(&format!("t:{name}"));
        for a in list {
            e = e.child(Element::new("t:Address").child(Element::new("t:EmailAddress").text(a)));
        }
        (name, e)
    }
    let flag = |name: &'static str| (name, Element::new(&format!("t:{name}")).text("true"));
    Ok(match condition {
        Condition::Category(t) => strings("Categories", t),
        Condition::BodyContains(t) => strings("ContainsBodyStrings", t),
        Condition::HeaderContains(t) => strings("ContainsHeaderStrings", t),
        Condition::ToContains(t) => strings("ContainsRecipientStrings", t),
        Condition::FromContains(t) => strings("ContainsSenderStrings", t),
        Condition::SubjectOrBodyContains(t) => strings("ContainsSubjectOrBodyStrings", t),
        Condition::SubjectContains(t) => strings("ContainsSubjectStrings", t),
        Condition::From(p) => people("FromAddresses", p),
        Condition::HasAttachment => flag("HasAttachments"),
        Condition::Importance(i) => ("Importance", Element::new("t:Importance").text(importance(*i))),
        Condition::AutomaticReply => flag("IsAutomaticReply"),
        Condition::MeetingRequest => flag("IsMeetingRequest"),
        Condition::NotToMe => flag("NotSentToMe"),
        Condition::CcMe => flag("SentCcMe"),
        Condition::SentOnlyToMe => flag("SentOnlyToMe"),
        Condition::SentTo(p) => people("SentToAddresses", p),
        Condition::ToMe => flag("SentToMe"),
        Condition::ToOrCcMe => flag("SentToOrCcMe"),
        Condition::Sensitivity(s) => ("Sensitivity", Element::new("t:Sensitivity").text(sensitivity(*s))),
        Condition::SizeBetween { min, max } => (
            "WithinSizeRange",
            Element::new("t:WithinSizeRange")
                .child(Element::new("t:MinimumSize").text(&(*min).min(MAX_SIZE).to_string()))
                .child(Element::new("t:MaximumSize").text(&(*max).min(MAX_SIZE).to_string())),
        ),
        Condition::Flagged => return Err("the server's rules have no condition on the owner's flag"),
        Condition::ReceivedBetween { .. } => return Err("the server's rules have no condition on the day mail came"),
    })
}

fn importance(i: Importance) -> &'static str {
    match i {
        Importance::Low => "Low",
        Importance::Normal => "Normal",
        Importance::High => "High",
    }
}

fn sensitivity(s: Sensitivity) -> &'static str {
    match s {
        Sensitivity::Normal => "Normal",
        Sensitivity::Personal => "Personal",
        Sensitivity::Private => "Private",
        Sensitivity::Confidential => "Confidential",
    }
}

/// The schema's order of the predicates ([MS-OXWSRULES] `RulePredicatesType`).
const PREDICATES: &[&str] = &[
    "Categories",
    "ContainsBodyStrings",
    "ContainsHeaderStrings",
    "ContainsRecipientStrings",
    "ContainsSenderStrings",
    "ContainsSubjectOrBodyStrings",
    "ContainsSubjectStrings",
    "FlaggedForAction",
    "FromAddresses",
    "FromConnectedAccounts",
    "HasAttachments",
    "Importance",
    "IsApprovalRequest",
    "IsAutomaticForward",
    "IsAutomaticReply",
    "IsEncrypted",
    "IsMeetingRequest",
    "IsMeetingResponse",
    "IsNDR",
    "IsPermissionControlled",
    "IsReadReceipt",
    "IsSigned",
    "IsVoicemail",
    "ItemClasses",
    "MessageClassifications",
    "NotSentToMe",
    "SentCcMe",
    "SentOnlyToMe",
    "SentToAddresses",
    "SentToMe",
    "SentToOrCcMe",
    "Sensitivity",
    "WithinDateRange",
    "WithinSizeRange",
];

/// `Conditions` or `Exceptions`: one of each kind, in the schema's order. With `merge`
/// (exceptions, any of which leaves a message alone), two of a kind that list words or people
/// are one list of them; two the same are one.
fn predicates(name: &str, parts: &[Condition], merge: bool) -> Result<Element, &'static str> {
    let mut kept: Vec<(&'static str, Condition)> = Vec::new();
    for part in parts {
        let (kind, _) = predicate(part)?;
        match kept.iter_mut().find(|(had, _)| *had == kind) {
            None => kept.push((kind, part.clone())),
            Some((_, had)) if had == part => {}
            Some((_, had)) if merge && part.words().is_some() => {
                let mut words = had.words().unwrap_or_default().to_vec();
                for w in part.words().unwrap_or_default() {
                    if !words.contains(w) {
                        words.push(w.clone());
                    }
                }
                *had = had.with_words(words);
            }
            Some(_) => {
                return Err(if merge {
                    "the server's rules have one exception of each kind"
                } else {
                    "the server's rules have one condition of each kind"
                });
            }
        }
    }
    kept.sort_by_key(|(kind, _)| PREDICATES.iter().position(|p| p == kind).unwrap_or(usize::MAX));
    let mut e = Element::new(name);
    for (_, condition) in &kept {
        e = e.child(predicate(condition)?.1);
    }
    Ok(e)
}

/// The `t:Rule` of a rule to be made on the server, or why it can't be.
pub fn rule_element(rule: &RemoteRule) -> Result<Element, &'static str> {
    if !rule.unknown.is_empty() {
        return Err("a rule with parts this version doesn't know isn't made again");
    }
    if rule.conditions.is_empty() {
        return Err("a rule without conditions isn't made on the server");
    }
    if rule.actions.is_empty() && rule.move_to.is_empty() && rule.copy_to.is_empty() {
        return Err("a rule that does nothing isn't made on the server");
    }
    let conditions = predicates("t:Conditions", &rule.conditions, false)?;
    let exceptions = predicates("t:Exceptions", &rule.exceptions, true)?;
    let mut categories: Vec<&str> = Vec::new();
    let mut mark_read = false;
    let mut delete = false;
    let mut mark: Option<Importance> = None;
    for action in &rule.actions {
        match action {
            Action::Categorize(c) => {
                if !categories.contains(&c.as_str()) {
                    categories.push(c);
                }
            }
            Action::MarkRead => mark_read = true,
            Action::SetImportance(i) => {
                if mark.is_some_and(|had| had != *i) {
                    return Err("the server's rules set one importance");
                }
                mark = Some(*i);
            }
            Action::Delete => delete = true,
            Action::Flag | Action::FlagFor(_) | Action::ClearFlag => return Err("the server's rules can't flag mail"),
            Action::ClearCategories => return Err("the server's rules can't clear categories"),
            Action::MoveTo(_) | Action::CopyTo(_) => return Err("a folder a rule puts mail in is named by the server's id"),
        }
    }
    for folder in [&rule.move_to, &rule.copy_to] {
        if !folder.is_empty() && !valid_id(folder) {
            return Err("that isn't a folder the server could have");
        }
    }
    // Actions in the schema's order (`RuleActionsType`).
    let mut actions = Element::new("t:Actions");
    if !categories.is_empty() {
        let mut e = Element::new("t:AssignCategories");
        for c in categories {
            e = e.child(Element::new("t:String").text(c));
        }
        actions = actions.child(e);
    }
    let folder = |name: &str, id: &str| Element::new(name).child(Element::new("t:FolderId").attr("Id", id));
    if !rule.copy_to.is_empty() {
        actions = actions.child(folder("t:CopyToFolder", &rule.copy_to));
    }
    if delete {
        actions = actions.child(Element::new("t:Delete").text("true"));
    }
    if let Some(i) = mark {
        actions = actions.child(Element::new("t:MarkImportance").text(importance(i)));
    }
    if mark_read {
        actions = actions.child(Element::new("t:MarkAsRead").text("true"));
    }
    if !rule.move_to.is_empty() {
        actions = actions.child(folder("t:MoveToFolder", &rule.move_to));
    }
    if rule.stop {
        actions = actions.child(Element::new("t:StopProcessingRules").text("true"));
    }
    let mut element = Element::new("t:Rule")
        .child(Element::new("t:DisplayName").text(&rule.name))
        .child(Element::new("t:Priority").text(&rule.sequence.max(1).to_string()))
        .child(Element::new("t:IsEnabled").text(if rule.enabled { "true" } else { "false" }))
        .child(conditions);
    if !rule.exceptions.is_empty() {
        element = element.child(exceptions);
    }
    Ok(element.child(actions))
}

/// One `UpdateInboxRules` request: one operation, for the mailbox of one address.
#[derive(Clone, PartialEq, Eq)]
pub struct UpdateInboxRules {
    address: String,
    remove_outlook_copy: bool,
    operation: Element,
}

impl std::fmt::Debug for UpdateInboxRules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpdateInboxRules").field("remove_outlook_copy", &self.remove_outlook_copy).finish_non_exhaustive()
    }
}

impl UpdateInboxRules {
    /// Make `rule` (a `t:Rule` without a `RuleId`).
    pub fn create(address: &str, rule: Element) -> Option<Self> {
        Self::with(address, Element::new("t:CreateRuleOperation").child(rule))
    }

    /// Replace the rule with `rule` (a `t:Rule` with its `RuleId`, [`ServerRules::patched`]).
    pub fn set(address: &str, rule: Element) -> Option<Self> {
        Self::with(address, Element::new("t:SetRuleOperation").child(rule))
    }

    /// Delete the rule `id`.
    pub fn delete(address: &str, id: &str) -> Option<Self> {
        if !valid_id(id) {
            return None;
        }
        Self::with(address, Element::new("t:DeleteRuleOperation").child(Element::new("t:RuleId").text(id)))
    }

    fn with(address: &str, operation: Element) -> Option<Self> {
        address_of(address).map(|address| Self { address, remove_outlook_copy: false, operation })
    }

    /// With `RemoveOutlookRuleBlob`: Outlook's own copy of the rules is removed with it. Only on
    /// the owner's yes.
    #[must_use]
    pub fn removing_outlook_copy(mut self) -> Self {
        self.remove_outlook_copy = true;
        self
    }

    /// The operation, children in the schema's order.
    pub fn element(&self) -> Element {
        let mut e = Element::new("m:UpdateInboxRules").child(Element::new("m:MailboxSmtpAddress").text(&self.address));
        if self.remove_outlook_copy {
            e = e.child(Element::new("m:RemoveOutlookRuleBlob").text("true"));
        }
        e.child(Element::new("m:Operations").child(self.operation.clone()))
    }

    /// Whether the server took it: Ok, or the refusal, with the validation error's code when it
    /// gave one (`ErrorInboxRulesValidationError`).
    pub fn answer(&self, reply: &Reply) -> Result<(), (Error, String)> {
        let response = reply.response("UpdateInboxRules").ok_or((Error::Unexpected, String::new()))?;
        let message = Message::read(response).map_err(|e| (e, String::new()))?;
        if message.class() != ResponseClass::Error {
            return Ok(());
        }
        let code = response
            .child_in(MESSAGES, "RuleOperationErrors")
            .and_then(|errors| errors.children.first())
            .and_then(|error| error.child_in(TYPES, "ValidationErrors"))
            .and_then(|list| list.children.first())
            .and_then(|error| error.child_in(TYPES, "ErrorCode"))
            .map(|code| code.text.trim().chars().filter(char::is_ascii_alphanumeric).take(64).collect::<String>())
            .unwrap_or_default();
        Err((message.ok().err().unwrap_or(Error::Unexpected), code))
    }
}

/// What a job of [`rules`] came to.
#[derive(Debug, Default)]
pub struct RulesRun {
    /// What the server made of each change, in the order sent.
    pub uploaded: RulesUploaded,
    /// The server's rules after the changes, when they could be read.
    pub download: Option<RulesDownload>,
    /// There were changes to send, the mailbox holds Outlook's own copy of the rules, and the
    /// owner hasn't said it may go: nothing was sent.
    pub outlook_copy: bool,
    /// The password was turned down.
    pub unauthorized: bool,
    /// What went wrong otherwise, when something did.
    pub error: Option<Error>,
}

/// Tells the server of the mailbox of `address` what `upload` says, one change a request, then
/// reads its rules whole. `remove_outlook_copy`: the owner said Outlook's own copy of the rules
/// may go (else, when there is one, nothing is sent). A busy server is waited for (`wait`, false
/// when the job was called off). Nothing goes once `cancel` is set.
pub async fn rules<E: HttpExchange>(
    client: &Client,
    exchange: &E,
    address: &str,
    upload: &RulesUpload,
    remove_outlook_copy: bool,
    cancel: &AtomicBool,
    wait: &mut dyn FnMut(u32) -> bool,
) -> RulesRun {
    let mut run = RulesRun::default();
    run.uploaded.account = upload.account;
    run.uploaded.email = upload.email.clone();
    let Some(get) = GetInboxRules::new(address) else {
        run.error = Some(Error::Unexpected);
        return run;
    };
    let mut server = match ask(client, exchange, &get.element(), &|r| get.answer(r), cancel, wait).await {
        Ok(server) => server,
        Err(e) => {
            run.unauthorized = matches!(e, Error::Unauthorized);
            run.error = Some(e);
            return run;
        }
    };
    let ops: Vec<&RuleOp> = upload.ops.iter().take(MAX_RULE_OPS).collect();
    if !ops.is_empty() && server.outlook_copy && !remove_outlook_copy {
        run.outlook_copy = true;
    } else {
        for op in ops {
            let outcome = |result: RuleResult, error: &str| RuleOutcome {
                kind: op.kind,
                rule: op.rule,
                id: op.id.clone(),
                result,
                enabled: op.enabled,
                sequence: op.sequence,
                error: error.into(),
                ..Default::default()
            };
            let request = match op.kind {
                RuleOpKind::Create => {
                    let mut rule = op.body.clone().unwrap_or_default();
                    rule.tidy();
                    match rule_element(&rule) {
                        Ok(element) => UpdateInboxRules::create(address, element),
                        Err(why) => {
                            run.uploaded.outcomes.push(outcome(RuleResult::Refused, why));
                            continue;
                        }
                    }
                }
                RuleOpKind::Update => {
                    if op.enabled.is_none() && op.sequence.is_none() {
                        run.uploaded.outcomes.push(outcome(RuleResult::Refused, "the change says nothing that could be sent"));
                        continue;
                    }
                    if !server.rules.iter().any(|r| r.id == op.id) {
                        run.uploaded.outcomes.push(gone_or_unread(&server, &outcome));
                        continue;
                    }
                    match server.patched(&op.id, op.enabled, op.sequence) {
                        Some(element) => UpdateInboxRules::set(address, element),
                        None => {
                            run.uploaded.outcomes.push(outcome(
                                RuleResult::Refused,
                                "the server's copy of this rule couldn't be read whole, so it isn't written back",
                            ));
                            continue;
                        }
                    }
                }
                RuleOpKind::Delete => {
                    if !server.rules.iter().any(|r| r.id == op.id) {
                        run.uploaded.outcomes.push(gone_or_unread(&server, &outcome));
                        continue;
                    }
                    UpdateInboxRules::delete(address, &op.id)
                }
            };
            let Some(request) = request else {
                run.uploaded.outcomes.push(outcome(RuleResult::Refused, "that isn't a rule the server could have"));
                continue;
            };
            let request = if server.outlook_copy && remove_outlook_copy { request.removing_outlook_copy() } else { request };
            let answer = ask_once(client, exchange, &request, cancel, wait).await;
            let mut done = outcome(RuleResult::Done, "");
            let stop = match answer {
                Ok(()) => {
                    // The removal of Outlook's copy went with the first change: not again.
                    server.outlook_copy = false;
                    if op.kind == RuleOpKind::Create {
                        // The answer says nothing of the new rule's id: the one the server has now
                        // that it didn't before, of that name.
                        match ask(client, exchange, &get.element(), &|r| get.answer(r), cancel, wait).await {
                            Ok(after) => {
                                let name = op.body.as_ref().map(|r| r.name.trim().to_string()).unwrap_or_default();
                                let new = after.rules.iter().find(|r| !server.rules.iter().any(|had| had.id == r.id) && r.name.trim() == name);
                                match new {
                                    Some(made) => {
                                        done.id = made.id.clone();
                                        done.enabled = Some(made.enabled);
                                        done.sequence = Some(made.sequence);
                                    }
                                    None => {
                                        done.result = RuleResult::Refused;
                                        done.error = "the server made it and didn't say what it is called".into();
                                    }
                                }
                                server = after;
                            }
                            Err(_) => {
                                done.result = RuleResult::Refused;
                                done.error = "the server made it and didn't say what it is called".into();
                            }
                        }
                    }
                    false
                }
                Err((Error::Unauthorized, _)) => {
                    run.unauthorized = true;
                    run.error = Some(Error::Unauthorized);
                    break;
                }
                Err((Error::Server(ResponseCode::AccessDenied), _)) => {
                    done.result = RuleResult::Denied;
                    done.error = "this account may not change its rules".into();
                    true
                }
                Err((Error::Server(ResponseCode::Other(code)), _)) if code.contains("RuleBlob") => {
                    // (The server keeps Outlook's own copy after all: asked first, next time.)
                    run.outlook_copy = true;
                    done.result = RuleResult::Failed;
                    done.error = "Outlook keeps its own copy of the rules on this mailbox".into();
                    true
                }
                Err((Error::Server(_), validation)) if op.kind != RuleOpKind::Create && validation == "RuleNotFound" => {
                    done.result = RuleResult::Gone;
                    false
                }
                Err((Error::Busy { .. } | Error::Transport(_) | Error::Status(_), _)) => {
                    done.result = RuleResult::Failed;
                    done.error = "the Exchange server is busy or couldn't be reached".into();
                    true
                }
                Err((Error::Server(code), validation)) => {
                    done.result = RuleResult::Refused;
                    done.error = if validation.is_empty() {
                        format!("the Exchange server refused it ({})", code)
                    } else {
                        format!("the Exchange server refused it ({validation})")
                    };
                    false
                }
                Err((e, _)) => {
                    done.result = RuleResult::Failed;
                    done.error = e.to_string();
                    true
                }
            };
            run.uploaded.outcomes.push(done);
            if stop {
                break;
            }
        }
    }
    for outcome in &mut run.uploaded.outcomes {
        outcome.tidy();
    }
    if run.unauthorized {
        return run;
    }
    match ask(client, exchange, &get.element(), &|r| get.answer(r), cancel, wait).await {
        Ok(after) => run.download = Some(after.download()),
        Err(e) => {
            run.error.get_or_insert(e);
        }
    }
    run
}

/// What became of a change of a rule the server's list doesn't have: gone, when the list was read
/// whole; else not known, and tried again later.
fn gone_or_unread(server: &ServerRules, outcome: &dyn Fn(RuleResult, &str) -> RuleOutcome) -> RuleOutcome {
    if server.complete { outcome(RuleResult::Gone, "") } else { outcome(RuleResult::Failed, "the server's rules couldn't all be read") }
}

/// Sends `request`, which changes something, never twice unasked: a busy server's SOAP answer
/// (given before anything is done) is waited for and the request made again, at most
/// [`BUSY_TRIES`] times.
async fn ask_once<E: HttpExchange>(
    client: &Client,
    exchange: &E,
    request: &UpdateInboxRules,
    cancel: &AtomicBool,
    wait: &mut dyn FnMut(u32) -> bool,
) -> Result<(), (Error, String)> {
    let mut tries = 0u32;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err((Error::Transport(TransportError::Aborted), String::new()));
        }
        tries = tries.saturating_add(1);
        let answer = match client.call_once(exchange, &request.element()).await {
            Ok(reply) => request.answer(&reply),
            Err(e) => Err((e, String::new())),
        };
        match answer {
            Err((Error::Busy { back_off_ms }, _)) if tries <= BUSY_TRIES => {
                if !wait(back_off_ms) {
                    return Err((Error::Transport(TransportError::Aborted), String::new()));
                }
            }
            other => return other,
        }
    }
}

/// `text` as an address a mailbox is named by.
fn address_of(text: &str) -> Option<String> {
    let text = text.trim();
    let (local, domain) = text.split_once('@')?;
    let fine = !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && text.len() <= MAX_ADDRESS
        && !text.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '<' | '>' | '"' | ',' | ';' | '(' | ')'));
    fine.then(|| text.to_owned())
}
