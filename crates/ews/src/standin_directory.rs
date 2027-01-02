// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The stand-in's address list (#1262): `ResolveNames` over [`State::directory`], as
//! [MS-OXWSRSLNM] documents it. A text matches a person whose name has a word that starts with
//! it, or whose address does; nobody is `ErrorNameResolutionNoResults` (an error), one person
//! `NoError`, several the warning `ErrorNameResolutionMultipleResults`, at most 100 of them with
//! `TotalItemsInView` saying how many there were. And `GetMailTips` of [MS-OXWMT] for the tip
//! `InvalidRecipient`, which knows somebody hidden from the list too: for the first 50 recipients
//! alone, without a word of the others, as one server does.

use crate::soap::{MESSAGES, TYPES};
use crate::standin::{Check, Refusal, State, invalid, response};
use crate::xml::{Node, escape};

/// A person (or list) in the stand-in's address list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub email: String,
    /// The `MailboxType` it is answered with (`Mailbox`, `PublicDL`, `Contact`).
    pub kind: String,
    pub company: String,
    pub department: String,
    pub title: String,
    /// Its business phone number.
    pub phone: String,
    /// Its mobile phone number.
    pub mobile: String,
    pub office: String,
    /// Written into its `Contact` as a home phone number, which a client is not to keep.
    pub home: String,
    /// Its S/MIME certificates, in the Offline Address Book only: the first list goes into
    /// `PidTagUserX509Certificate`, the second into `PidTagAddressBookX509Certificate`.
    pub certificates: (Vec<Vec<u8>>, Vec<Vec<u8>>),
    /// The other addresses its mailbox takes mail at: proxy addresses `smtp:` in the Offline
    /// Address Book, and the first two after its own in its `Contact`'s `EmailAddresses` (the
    /// schema's three entries).
    pub aliases: Vec<String>,
    /// Takes mail and is in no address list: neither `ResolveNames` nor the Offline Address Book
    /// has it.
    pub hidden: bool,
}

impl Person {
    /// A person's mailbox of this name and address.
    pub fn new(name: &str, email: &str) -> Self {
        Self { name: name.into(), email: email.into(), kind: "Mailbox".into(), ..Default::default() }
    }
}

/// The most people one answer lists, as Exchange's.
const MOST: usize = 100;

impl State {
    pub(crate) fn resolve_names(&self, operation: &Node) -> Result<(u16, String, String), Refusal> {
        Check::is(operation, MESSAGES, "ResolveNames", &["ReturnFullContactData", "SearchScope", "ContactDataShape"])?;
        Check::attribute(operation, "ReturnFullContactData")?;
        let scope = operation.attribute("SearchScope").unwrap_or("ActiveDirectoryContacts");
        if !matches!(scope, "ActiveDirectory" | "ActiveDirectoryContacts" | "Contacts" | "ContactsActiveDirectory") {
            return Err(invalid("SearchScope is not one of the schema's"));
        }
        let parts = Check::children(operation, MESSAGES, &["ParentFolderIds", "UnresolvedEntry"])?;
        let entry = Check::required(operation, parts.get(1).copied().flatten(), "UnresolvedEntry")?;
        Check::is(entry, MESSAGES, "UnresolvedEntry", &[])?;
        let text = entry.text.trim().to_lowercase();
        if text.is_empty() {
            return Err(invalid("UnresolvedEntry is empty"));
        }
        let full = operation.attribute("ReturnFullContactData") == Some("true");
        // (Only the address list is searched with `ActiveDirectory`: this stand-in's mailbox has no
        // contacts that another scope would add.)
        let found: Vec<&Person> = self
            .directory
            .iter()
            .filter(|p| !p.hidden)
            .filter(|p| p.name.to_lowercase().split_whitespace().any(|word| word.starts_with(&text)) || p.email.to_lowercase().starts_with(&text))
            .collect();
        if found.is_empty() {
            let message = "<m:ResolveNamesResponseMessage ResponseClass=\"Error\"><m:MessageText>No results were found.</m:MessageText>\
                 <m:ResponseCode>ErrorNameResolutionNoResults</m:ResponseCode><m:DescriptiveLinkKey>0</m:DescriptiveLinkKey></m:ResolveNamesResponseMessage>";
            return Ok((200, "ErrorNameResolutionNoResults".into(), response("ResolveNames", message)));
        }
        let listed: String = found.iter().take(MOST).map(|p| resolution(p, full)).collect();
        let (class, code) = if found.len() == 1 { ("Success", "NoError") } else { ("Warning", "ErrorNameResolutionMultipleResults") };
        let text_line = if class == "Warning" { "<m:MessageText>Multiple results were found.</m:MessageText>" } else { "" };
        let message = format!(
            "<m:ResolveNamesResponseMessage ResponseClass=\"{class}\">{text_line}<m:ResponseCode>{code}</m:ResponseCode>\
             <m:ResolutionSet TotalItemsInView=\"{total}\" IncludesLastItemInRange=\"{last}\">{listed}</m:ResolutionSet></m:ResolveNamesResponseMessage>",
            total = found.len(),
            last = found.len() <= MOST,
        );
        Ok((200, code.into(), response("ResolveNames", &message)))
    }

    pub(crate) fn get_mail_tips(&self, operation: &Node) -> Result<(u16, String, String), Refusal> {
        Check::is(operation, MESSAGES, "GetMailTips", &[])?;
        let parts = Check::children(operation, MESSAGES, &["SendingAs", "Recipients", "MailTipsRequested"])?;
        let part = |at: usize, name: &str| Check::required(operation, parts.get(at).copied().flatten(), name);
        let address = |node: &Node| -> Result<String, Refusal> {
            let parts = Check::children(node, TYPES, &["EmailAddress", "RoutingType"])?;
            Ok(Check::required(node, parts.first().copied().flatten(), "EmailAddress")?.text.trim().to_owned())
        };
        address(part(0, "SendingAs")?)?;
        if part(2, "MailTipsRequested")?.text.trim() != "InvalidRecipient" {
            return Err(invalid("this stand-in has the tip InvalidRecipient alone"));
        }
        let mut messages = String::new();
        for recipient in part(1, "Recipients")?.children.iter().take(50) {
            Check::is(recipient, TYPES, "Mailbox", &[])?;
            let email = address(recipient)?;
            let is = |other: &String| other.eq_ignore_ascii_case(&email);
            if self.tips_silent.iter().any(is) {
                messages.push_str(
                    "<m:MailTipsResponseMessageType ResponseClass=\"Error\"><m:ResponseCode>ErrorInvalidRecipients</m:ResponseCode></m:MailTipsResponseMessageType>",
                );
                continue;
            }
            let known = self.directory.iter().any(|p| is(&p.email) || p.aliases.iter().any(is))
                || self.takes_all.iter().any(|domain| email.rsplit_once('@').is_some_and(|(_, at)| at.eq_ignore_ascii_case(domain)));
            messages.push_str(&format!(
                "<m:MailTipsResponseMessageType ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:MailTips><t:RecipientAddress>\
                 <t:EmailAddress>{}</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType></t:RecipientAddress><t:PendingMailTips>{}</t:PendingMailTips>\
                 <t:InvalidRecipient>{}</t:InvalidRecipient></m:MailTips></m:MailTipsResponseMessageType>",
                escape(&email),
                if self.tips_pending.iter().any(is) { "InvalidRecipient" } else { "" },
                !known
            ));
        }
        let body = response("GetMailTips", &messages);
        let head = "<m:ResponseMessages>";
        Ok((
            200,
            "NoError".into(),
            body.replacen(head, &format!("<m:ResponseCode>NoError</m:ResponseCode>{head}"), 1).replacen(
                "<m:GetMailTipsResponse",
                "<m:GetMailTipsResponse ResponseClass=\"Success\"",
                1,
            ),
        ))
    }
}

fn resolution(p: &Person, full: bool) -> String {
    let mailbox = format!(
        "<t:Mailbox><t:Name>{}</t:Name><t:EmailAddress>{}</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType><t:MailboxType>{}</t:MailboxType></t:Mailbox>",
        escape(&p.name),
        escape(&p.email),
        escape(&p.kind)
    );
    let contact = if full {
        let field = |name: &str, value: &str| if value.is_empty() { String::new() } else { format!("<t:{name}>{}</t:{name}>", escape(value)) };
        format!(
            "<t:Contact>{}{}{}{}{}{}{}</t:Contact>",
            field("DisplayName", &p.name),
            emails(p),
            field("CompanyName", &p.company),
            phones(p),
            field("Department", &p.department),
            field("JobTitle", &p.title),
            field("OfficeLocation", &p.office),
        )
    } else {
        String::new()
    };
    format!("<t:Resolution>{mailbox}{contact}</t:Resolution>")
}

/// Its `EmailAddresses`, as Exchange writes a directory entry's: its own address and then its
/// other addresses, each with its routing type before it, the schema's three keys at most.
fn emails(p: &Person) -> String {
    let entries: String = std::iter::once(format!("SMTP:{}", p.email))
        .chain(p.aliases.iter().map(|a| format!("smtp:{a}")))
        .take(3)
        .enumerate()
        .map(|(i, address)| format!("<t:Entry Key=\"EmailAddress{}\">{}</t:Entry>", i + 1, escape(&address)))
        .collect();
    format!("<t:EmailAddresses>{entries}</t:EmailAddresses>")
}

/// Its `PhoneNumbers`, in the schema's form; none when it has no number.
fn phones(p: &Person) -> String {
    let entries: String = [("BusinessPhone", &p.phone), ("HomePhone", &p.home), ("MobilePhone", &p.mobile)]
        .iter()
        .filter(|(_, number)| !number.is_empty())
        .map(|(key, number)| format!("<t:Entry Key=\"{key}\">{}</t:Entry>", escape(number)))
        .collect();
    if entries.is_empty() { String::new() } else { format!("<t:PhoneNumbers>{entries}</t:PhoneNumbers>") }
}
