// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Asking whether anybody has an address (`GetMailTips`): the request, the reader and the run
//! against the strict stand-in.

use std::collections::HashSet;
use std::sync::atomic::AtomicBool;

use crate::mailtips::{MAX_RECIPIENTS, MailTips, NOBODY, which_exist};
use crate::standin::{AUTHORIZATION, StandIn, block_on};
use crate::standin_directory::Person;
use crate::*;

const URL: &str = "http://127.0.0.1:1/EWS/Exchange.asmx";
const ME: &str = "me@example.org";

fn ask(standin: &StandIn, addresses: &[String]) -> (HashSet<String>, Option<Error>) {
    let (known, error) = ask_all(standin, addresses);
    (known.exist, error)
}

fn ask_all(standin: &StandIn, addresses: &[String]) -> (MailTips, Option<Error>) {
    let client = Client::new(URL, Secret::new(AUTHORIZATION)).unwrap();
    block_on(which_exist(&client, standin, ME, addresses, &AtomicBool::new(false))).unwrap()
}

fn organisation() -> StandIn {
    let standin = StandIn::new();
    standin.state().directory = vec![
        Person { aliases: vec!["a.byron@example.org".into()], ..Person::new("Ada Lovelace", "ada@example.org") },
        Person { hidden: true, ..Person::new("Alerts", "alerts@example.org") },
    ];
    standin
}

fn addresses(all: &[&str]) -> Vec<String> {
    all.iter().map(|a| (*a).to_owned()).collect()
}

fn set(all: &[&str]) -> HashSet<String> {
    addresses(all).into_iter().collect()
}

#[test]
fn a_mailbox_hidden_from_the_list_is_said_to_exist_and_one_that_is_gone_not() {
    let standin = organisation();
    let (exist, error) = ask(&standin, &addresses(&["Alerts@example.org", "a.byron@example.org", "gone@example.org"]));
    assert_eq!((exist, error), (set(&["alerts@example.org", "a.byron@example.org"]), None));
    // One request, for that one tip, which writes nothing; and one made-up address beside them.
    let state = standin.state();
    assert!(state.writes.is_empty());
    let [asked] = state.requests.as_slice() else { panic!("{:?}", state.requests) };
    assert!(asked.body.contains("<m:MailTipsRequested>InvalidRecipient</m:MailTipsRequested>"), "{}", asked.body);
    assert!(asked.body.contains(&format!("{NOBODY}@example.org")));
    assert_eq!(asked.body.matches("<t:Mailbox>").count(), 4);
}

/// In a domain the organisation shares with another mail system the server says that every address
/// exists, the made-up one too: nobody there is said to be gone, not even one it didn't get to.
#[test]
fn a_domain_where_everybody_exists_keeps_its_addresses() {
    let standin = organisation();
    standin.state().takes_all = vec!["example.org".into()];
    standin.state().tips_pending = vec!["slow@example.org".into()];
    let all = addresses(&["alerts@example.org", "Elsewhere@example.org", "slow@example.org", "gone@example.net", "no address"]);
    let (known, error) = ask_all(&standin, &all);
    assert_eq!((known.exist, error), (set(&["alerts@example.org", "elsewhere@example.org", "slow@example.org"]), None));
    assert_eq!(known.nobodys, set(&["gone@example.net", "no address"]), "the other domain is told apart");
}

#[test]
fn many_addresses_are_asked_about_in_requests_a_server_answers_whole() {
    let standin = organisation();
    let mut all: Vec<String> = (0..60).map(|n| format!("gone{n}@d{n}.example.org")).collect();
    all.push("alerts@example.org".into());
    assert_eq!(ask(&standin, &all), (set(&["alerts@example.org"]), None));
    let state = standin.state();
    assert_eq!(state.requests.len(), 3);
    assert!(state.requests.iter().all(|r| r.body.matches("<t:Mailbox>").count() <= MAX_RECIPIENTS));
}

/// The first sign that the server doesn't like it ends it, with what was said before.
#[test]
fn a_server_that_is_busy_or_refuses_is_not_asked_again() {
    let standin = organisation();
    standin.state().busy_ops = vec!["GetMailTips".into()];
    let all: Vec<String> = (0..80).map(|n| format!("gone{n}@example.org")).collect();
    let (exist, error) = ask(&standin, &all);
    assert!(exist.is_empty() && matches!(error, Some(Error::Busy { .. })), "{error:?}");
    assert_eq!(standin.state().requests.len(), 1);
    let standin = organisation();
    standin.state().blocked = Some("Disabled".into());
    assert!(ask(&standin, &all).1.is_some());
    assert_eq!(standin.state().requests.len(), 1);
    // Told to stop before it began: nothing is asked.
    let standin = organisation();
    let client = Client::new(URL, Secret::new(AUTHORIZATION)).unwrap();
    assert_eq!(block_on(which_exist(&client, &standin, ME, &all, &AtomicBool::new(true))).unwrap(), (MailTips::default(), None));
    assert!(standin.state().requests.is_empty());
}

/// A server that didn't get to an address in time hasn't said that nobody has it. What it says of the
/// others counts, whether or not it got to the made-up one.
#[test]
fn an_address_the_server_did_not_get_to_is_not_said_to_be_nobodys() {
    let standin = organisation();
    let all = addresses(&["ada@example.org", "alerts@example.org", "gone@example.org"]);
    standin.state().tips_pending = vec!["alerts@example.org".into()];
    let (known, error) = ask_all(&standin, &all);
    assert_eq!(known.exist, set(&["ada@example.org"]), "what it did say counts");
    assert_eq!(known.nobodys, set(&["gone@example.org"]), "either way");
    assert!(matches!(error, Some(Error::Busy { .. })), "{error:?}");
    standin.state().tips_pending = vec![format!("{NOBODY}@example.org")];
    let (known, error) = ask_all(&standin, &all);
    assert_eq!((known.exist, known.nobodys), (set(&["ada@example.org", "alerts@example.org"]), set(&["gone@example.org"])));
    assert!(error.is_none(), "{error:?}");
}

/// Nor has one that it refuses a word about, leaves out, or answers with neither yes nor no.
#[test]
fn an_address_with_no_answer_is_not_said_to_be_nobodys() {
    let standin = organisation();
    standin.state().tips_silent = vec!["alerts@example.org".into()];
    let (known, error) = ask_all(&standin, &addresses(&["ada@example.org", "alerts@example.org"]));
    assert_eq!((known.exist, known.nobodys), (set(&["ada@example.org"]), HashSet::new()));
    assert!(matches!(error, Some(Error::Busy { .. })), "{error:?}");
}

/// Only a plain "it exists" of an address that was asked about counts.
#[test]
fn anything_else_a_server_says_is_not_that_it_exists() {
    let ask = GetMailTips::new(ME, &addresses(&["ada@example.org", "alerts@example.org"]));
    let tips = |email: &str, rest: &str| {
        format!(
            "<m:MailTipsResponseMessageType ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode><m:MailTips>\
             <t:RecipientAddress><t:EmailAddress>{email}</t:EmailAddress><t:RoutingType>SMTP</t:RoutingType></t:RecipientAddress>{rest}</m:MailTips></m:MailTipsResponseMessageType>"
        )
    };
    let read = |head: &str, messages: &str| {
        let body = format!(
            "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" xmlns:t=\"http://schemas.microsoft.com/exchange/services/2006/types\" \
             xmlns:m=\"http://schemas.microsoft.com/exchange/services/2006/messages\"><s:Body><m:GetMailTipsResponse {head}\
             <m:ResponseMessages>{messages}</m:ResponseMessages></m:GetMailTipsResponse></s:Body></s:Envelope>"
        );
        ask.answer(&Reply::parse(body.as_bytes()).unwrap()).map(|said| (said.exist, said.nobodys))
    };
    let fine = "ResponseClass=\"Success\"><m:ResponseCode>NoError</m:ResponseCode>";
    let valid = "<t:PendingMailTips></t:PendingMailTips><t:InvalidRecipient>false</t:InvalidRecipient>";
    let nothing = || Ok((HashSet::new(), HashSet::new()));
    assert_eq!(read(fine, &tips("Ada@example.org", valid)), Ok((set(&["ada@example.org"]), HashSet::new())));
    let gone = "<t:InvalidRecipient>true</t:InvalidRecipient>";
    assert_eq!(read(fine, &tips("ada@example.org", gone)), Ok((HashSet::new(), set(&["ada@example.org"]))));
    for rest in [
        "<t:InvalidRecipient>maybe</t:InvalidRecipient>",
        "<t:PendingMailTips>OutOfOfficeMessage InvalidRecipient</t:PendingMailTips><t:InvalidRecipient>false</t:InvalidRecipient>",
        "<t:PendingMailTips/>",
        "",
    ] {
        assert_eq!(read(fine, &tips("ada@example.org", rest)), nothing(), "{rest}");
    }
    assert_eq!(read(fine, &tips("mallory@example.org", valid)), nothing(), "not asked about");
    let refused = "<m:MailTipsResponseMessageType ResponseClass=\"Error\"><m:ResponseCode>ErrorInvalidRecipients</m:ResponseCode></m:MailTipsResponseMessageType>";
    assert_eq!(read(fine, &[refused, &tips("alerts@example.org", valid)].concat()), Ok((set(&["alerts@example.org"]), HashSet::new())));
    let off = "ResponseClass=\"Error\"><m:ResponseCode>ErrorMailTipsDisabled</m:ResponseCode>";
    assert!(matches!(read(off, ""), Err(Error::Server(_))));
}

#[test]
fn who_is_asked_about_is_in_no_debug_text() {
    let said = format!("{:?}", GetMailTips::new(ME, &addresses(&["ada@example.org"])));
    assert!(said.contains("recipients: 1") && !said.contains("example.org"), "{said}");
}
