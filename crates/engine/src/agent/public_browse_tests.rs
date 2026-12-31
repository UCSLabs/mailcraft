// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The `publicFolders.list` approval question when two eligible Exchange accounts carry one
//! address: the yes binds to one account, but the owner can only answer for the server they can
//! see named — the label and the host tell the accounts apart, and the account id tells them
//! apart when even those match (#1270 review).

use serde_json::json;

use crate::Session;
use crate::agent::describe;

const ME: &str = "ada@example.org";
const ONE: &str = "https://one.example.org/EWS/Exchange.asmx";
const TWO: &str = "https://two.example.org/EWS/Exchange.asmx";

/// One session with `urls` as the addresses of as many Exchange accounts, all under [`ME`];
/// returns the session and the account ids in that order.
fn with_accounts(urls: &[&str]) -> (Session, Vec<u64>) {
    let mut s = Session::empty();
    let added = s.run("account.add", &json!({"email": ME, "kind": "exchange", "ews": {"url": urls[0]}})).unwrap();
    let mut ids = vec![added["id"].as_u64().unwrap()];
    for url in &urls[1..] {
        let mut twin = s.mailbox.account(ids[0]).unwrap().clone();
        twin.id = 0;
        twin.ews.as_mut().unwrap().url = (*url).to_owned();
        ids.push(s.mailbox.add_account(twin));
    }
    (s, ids)
}

fn asked(s: &Session, account: Option<u64>) -> String {
    let params = account.map_or(json!({}), |id| json!({"account": id}));
    describe(s, "publicFolders.list", &params)
}

#[test]
fn one_address_at_two_servers_is_asked_about_by_its_host() {
    let (s, ids) = with_accounts(&[ONE, TWO]);
    let first = asked(&s, Some(ids[0]));
    let second = asked(&s, Some(ids[1]));
    assert_ne!(first, second, "the two questions must not read alike: {first}");
    assert!(first.contains("one.example.org"), "the question says which server: {first}");
    assert!(second.contains("two.example.org"), "and so does the other: {second}");
    // (The browse asked for without naming an account resolves to the first eligible one; its
    // question names that host too.)
    assert!(asked(&s, None).contains("one.example.org"));
}

#[test]
fn one_address_and_server_twice_is_asked_about_by_the_account_number() {
    let (s, ids) = with_accounts(&[ONE, ONE]);
    let first = asked(&s, Some(ids[0]));
    let second = asked(&s, Some(ids[1]));
    assert_ne!(first, second, "even an exact twin is told apart: {first} vs {second}");
    assert!(first.contains(&format!("account {}", ids[0])), "the number says which: {first}");
    assert!(second.contains(&format!("account {}", ids[1])), "and so does the other: {second}");
}

#[test]
fn a_single_account_is_still_asked_about_concisely() {
    let (s, ids) = with_accounts(&[ONE]);
    let question = asked(&s, Some(ids[0]));
    assert!(question.contains("ada@example.org's"), "the plain form stays: {question}");
    assert!(!question.contains("account"), "nothing is named that no second account makes unclear: {question}");
}

/// The question names the Exchange sign-in the tree is walked with when it isn't the account's
/// address: a separately set user name is a principal of its own, and the yes is bound to it —
/// the owner sees it before saying yes. A user name that is the address says nothing new
/// (CodeRabbit on #1270).
#[test]
fn a_separate_exchange_sign_in_is_named_in_the_question() {
    let (mut s, ids) = with_accounts(&[ONE]);
    s.mailbox.account_mut(ids[0]).unwrap().ews.as_mut().unwrap().username = "EXAMPLE\\ada.l".into();
    let question = asked(&s, Some(ids[0]));
    assert!(question.contains("signed in as EXAMPLE\\ada.l"), "the sign-in is named: {question}");
    s.mailbox.account_mut(ids[0]).unwrap().ews.as_mut().unwrap().username = " Ada@Example.org ".into();
    let question = asked(&s, Some(ids[0]));
    assert!(!question.contains("signed in as"), "the address itself names nothing new: {question}");
    // (Beside a twin, the sign-in rides with the label and the host.)
    let (mut s, ids) = with_accounts(&[ONE, TWO]);
    s.mailbox.account_mut(ids[0]).unwrap().ews.as_mut().unwrap().username = "EXAMPLE\\ada.l".into();
    let question = asked(&s, Some(ids[0]));
    assert!(question.contains("signed in as EXAMPLE\\ada.l") && question.contains("one.example.org"), "{question}");
}

/// A yes to the question is one for the address it was asked about, which the lookup of where the
/// folders are names: with another, even one that reads the same as far as the question shows it,
/// it is asked again (CodeRabbit on #1270). Spelled otherwise it is the same address, and asked
/// about again only where the question then reads otherwise.
#[test]
fn a_yes_does_not_reach_another_address_of_the_account() {
    let (mut s, ids) = with_accounts(&[ONE]);
    let long = "a".repeat(100);
    let readdress = |s: &mut Session, end: &str| s.mailbox.account_mut(ids[0]).unwrap().email = format!("{long}{end}@example.org");
    s.mailbox.account_mut(ids[0]).unwrap().ews.as_mut().unwrap().username = "EXAMPLE\\ada.l".into();
    readdress(&mut s, "one");
    let params = json!({"account": ids[0]});
    let what = describe(&s, "publicFolders.list", &params);
    let shown = super::bind::Shown::new(&s, "publicFolders.list", &params, &what).unwrap();
    assert!(shown.check(&s, "publicFolders.list", &params).is_ok());
    readdress(&mut s, "ONE");
    assert!(shown.check(&s, "publicFolders.list", &params).is_ok(), "the same address");
    readdress(&mut s, "two");
    assert_eq!(describe(&s, "publicFolders.list", &params), what, "the question reads the same");
    assert!(shown.check(&s, "publicFolders.list", &params).is_err());

    let (mut s, ids) = with_accounts(&[ONE]);
    let params = json!({"account": ids[0]});
    let what = describe(&s, "publicFolders.list", &params);
    let shown = super::bind::Shown::new(&s, "publicFolders.list", &params, &what).unwrap();
    s.mailbox.account_mut(ids[0]).unwrap().email = "Ada@example.org".into();
    assert_ne!(describe(&s, "publicFolders.list", &params), what);
    assert!(shown.check(&s, "publicFolders.list", &params).is_err(), "another question than the one answered");
}
