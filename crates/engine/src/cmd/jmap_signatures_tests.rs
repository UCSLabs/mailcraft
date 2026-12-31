// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The signatures a JMAP server keeps for its identities, taken in (#3185).

use mailcraft_model::sync::{IdentitySignature, JmapMailResult, MAX_SIGNATURE_HTML, MAX_SIGNATURE_TEXT};
use mailcraft_model::{Id, MAX_SENDER_ADDRESSES, SenderAddress, ServerSignature, Signature};
use serde_json::json;

use crate::Session;
use crate::cmd::ews_signature::MAX_SIGNATURES;
use crate::cmd::jmap_mail::{apply_jmap_mail, jmap_mail_request};

const ME: &str = "ada@example.org";
const WORK: &str = "ada@work.example";
const MINE: &str = "ada@example.org (JMAP)";
const WORKS: &str = "ada@work.example (JMAP)";

fn session() -> (Session, Id) {
    let mut s = Session::empty();
    let jmap = json!({"session": "https://jmap.example.org/jmap/session", "bearer": true});
    let account = s.run("account.add", &json!({"email": ME, "kind": "jmap", "jmap": jmap})).unwrap()["id"].as_u64().unwrap();
    (s, account)
}

fn signature(email: &str, words: &str) -> IdentitySignature {
    IdentitySignature { email: email.into(), html: format!("<p>{words}</p>"), text: words.into() }
}

/// A run that read the list of addresses, then their signatures.
fn run(s: &mut Session, account: Id, signatures: Vec<IdentitySignature>) {
    let piece = JmapMailResult { account, email: ME.into(), partial: true, ..Default::default() };
    let listed = [ME, WORK].map(|email| SenderAddress { email: email.into(), ..Default::default() }).to_vec();
    apply_jmap_mail(s, JmapMailResult { identities: Some(listed), identities_state: Some("i1".into()), ..piece.clone() }).unwrap();
    assert_eq!(jmap_mail_request(s, account, false).unwrap().identities_since, None, "until its signatures are read, the list is read whole");
    apply_jmap_mail(s, JmapMailResult { signatures: Some(signatures), ..piece }).unwrap();
    assert_eq!(jmap_mail_request(s, account, false).unwrap().identities_since.as_deref(), Some("i1"));
}

fn plain(s: &Session, name: &str) -> String {
    s.mailbox.signature(name).map(|x| x.plain().trim().to_string()).unwrap_or_default()
}

/// What the account's new mail starts with, and its alias's, as the composer has it.
fn chosen(s: &mut Session, account: Id) -> (String, String) {
    let mut starts = |from: &str| {
        s.run("mail.new", &json!({"account": account, "from": from})).unwrap();
        let written = s.compose.take().unwrap();
        written.body.text().signature().map(|text| text.to_plain().trim().to_string()).unwrap_or_default()
    };
    (starts(""), starts(WORK))
}

#[test]
fn each_address_starts_with_the_signature_its_server_keeps_for_it() {
    let (mut s, account) = session();
    run(&mut s, account, vec![signature(WORK, "Ada, at work"), signature(ME, "Ada")]);
    assert_eq!((plain(&s, MINE), plain(&s, WORKS)), ("Ada".into(), "Ada, at work".into()));
    assert_eq!(chosen(&mut s, account), ("Ada".into(), "Ada, at work".into()));
    // An alias the server leaves out for a while has its own again when it is back.
    s.mailbox.account_mut(account).unwrap().sender_addresses.clear();
    run(&mut s, account, vec![signature(WORK, "Ada, at work"), signature(ME, "Ada")]);
    assert_eq!(chosen(&mut s, account).1, "Ada, at work");
    // The mailbox file keeps what was taken in.
    let file = serde_json::to_string(&s.mailbox).unwrap();
    let read: mailcraft_model::Mailbox = serde_json::from_str(&file).unwrap();
    assert_eq!(read.account(account).unwrap().server_signatures, s.mailbox.account(account).unwrap().server_signatures);
}

#[test]
fn an_alias_with_the_accounts_own_signature_has_no_copy_of_it() {
    let (mut s, account) = session();
    run(&mut s, account, vec![signature(ME, "Ada"), signature(WORK, "Ada")]);
    assert_eq!(s.mailbox.signatures.len(), 1);
    assert_eq!(chosen(&mut s, account), ("Ada".into(), "Ada".into()));
    // One it had of its own follows the server, to the same words too.
    run(&mut s, account, vec![signature(ME, "Ada"), signature(WORK, "Work")]);
    run(&mut s, account, vec![signature(ME, "Ada"), signature(WORK, "Ada")]);
    assert_eq!(plain(&s, WORKS), "Ada");
}

#[test]
fn what_the_owner_chose_or_changed_stays() {
    let (mut s, account) = session();
    s.run("signature.set", &json!({"name": "Mine", "text": "Mine"})).unwrap();
    s.run("signature.defaults", &json!({"account": account, "new": "Mine"})).unwrap();
    run(&mut s, account, vec![signature(ME, "Ada"), signature(WORK, "Work")]);
    assert_eq!(chosen(&mut s, account), ("Mine".into(), "Mine".into()), "the owner's choice for the account is its alias's too");
    // Edited here: it stays until the server's words change.
    s.run("signature.set", &json!({"name": MINE, "text": "edited"})).unwrap();
    run(&mut s, account, vec![signature(ME, "Ada"), signature(WORK, "Work")]);
    assert_eq!(plain(&s, MINE), "edited");
    run(&mut s, account, vec![signature(ME, "Ada L."), signature(WORK, "Work")]);
    assert_eq!((plain(&s, MINE), plain(&s, "Mine")), ("Ada L.".into(), "Mine".into()));
}

#[test]
fn a_renamed_one_is_followed_and_a_removed_one_comes_back_only_with_new_words() {
    let (mut s, account) = session();
    run(&mut s, account, vec![signature(ME, "Ada"), signature(WORK, "Work")]);
    s.run("signature.rename", &json!({"name": MINE, "to": "Home"})).unwrap();
    s.run("signature.remove", &json!({"name": WORKS})).unwrap();
    run(&mut s, account, vec![signature(ME, "Ada L."), signature(WORK, "Work")]);
    assert_eq!((plain(&s, "Home"), s.mailbox.signatures.len()), ("Ada L.".into(), 1));
    run(&mut s, account, vec![signature(WORK, "Work, new")]);
    assert_eq!(plain(&s, WORKS), "Work, new");
    assert_eq!(chosen(&mut s, account), ("Ada L.".into(), "Work, new".into()));
    assert_eq!(plain(&s, "Home"), "Ada L.", "one the server no longer has is not taken away");
}

#[test]
fn hostile_signatures_are_cleaned_or_left_out() {
    let (mut s, account) = session();
    let hostile = "<script>alert(1)</script><p onclick=\"x()\">Ada</p>";
    let big = IdentitySignature { html: "x".repeat(MAX_SIGNATURE_HTML + 1), ..signature(WORK, "") };
    let of = |email: &str, html: &str| IdentitySignature { email: email.into(), html: html.into(), text: String::new() };
    run(&mut s, account, vec![of("eve@evil.example", "Eve"), of("", "Nobody"), big, of(ME, hostile), signature(ME, "a second one")]);
    let names: Vec<_> = s.mailbox.signatures.iter().map(|x| x.name.clone()).collect();
    assert_eq!(names, [MINE], "only the account's own addresses, each once");
    let html = s.mailbox.signature(MINE).unwrap().html().expect("sent as written").to_owned();
    assert!(html.contains("Ada") && !html.contains("alert") && !html.contains("onclick"), "{html:?}");
}

#[test]
fn a_results_signatures_are_held_to_sizes_before_they_are_looked_at() {
    let big = |html: usize, text: usize| IdentitySignature { email: ME.into(), html: "x".repeat(html), text: "x".repeat(text) };
    let mut listed = vec![big(MAX_SIGNATURE_HTML + 1, 1), big(1, MAX_SIGNATURE_TEXT * 4 + 1), big(MAX_SIGNATURE_HTML, MAX_SIGNATURE_TEXT)];
    listed.extend((0..2_000).map(|_| signature(WORK, "Work")));
    let result = crate::cmd::jmap_down::bounded(JmapMailResult { signatures: Some(listed), ..Default::default() });
    let kept = result.signatures.unwrap();
    assert_eq!((kept.len(), kept[0].html.len()), (998, MAX_SIGNATURE_HTML));
}

#[test]
fn another_kind_of_account_takes_none() {
    let mut s = Session::empty();
    let account = s.run("account.add", &json!({"email": ME})).unwrap()["id"].as_u64().unwrap();
    assert!(super::take(&mut s.mailbox, account, &[signature(ME, "Ada")]).is_empty());
    assert!(s.mailbox.signatures.is_empty());
}

#[test]
fn a_choice_made_later_holds_for_the_alias_too() {
    let (mut s, account) = session();
    run(&mut s, account, vec![signature(ME, "Ada"), signature(WORK, "Work")]);
    let served = |s: &Session, reply| s.mailbox.account(account).unwrap().server_signature(WORK, reply).map(str::to_string);
    assert_eq!((served(&s, false), served(&s, true)), (Some(WORKS.into()), Some(WORKS.into())));
    s.run("signature.set", &json!({"name": "Mine", "text": "Mine"})).unwrap();
    s.run("signature.defaults", &json!({"account": account, "new": "Mine", "reply": MINE})).unwrap();
    assert_eq!((served(&s, false), served(&s, true)), (None, Some(WORKS.into())), "each kind of mail by its own choice");
    assert_eq!(chosen(&mut s, account), ("Mine".into(), "Mine".into()));
    // None is a choice as well.
    s.run("signature.defaults", &json!({"account": account, "new": "", "reply": ""})).unwrap();
    assert_eq!((served(&s, false), served(&s, true)), (None, None));
    assert_eq!(chosen(&mut s, account), (String::new(), String::new()));
}

#[test]
fn addresses_the_server_had_once_make_room_and_a_full_mailbox_is_tried_again() {
    let (mut s, account) = session();
    run(&mut s, account, vec![signature(ME, "Ada")]);
    let a = s.mailbox.account_mut(account).unwrap();
    let once = |n: usize| ServerSignature { email: format!("old{n}@example.org"), seen: 1, name: String::new() };
    a.server_signatures.taken.extend((0..MAX_SENDER_ADDRESSES).map(once));
    run(&mut s, account, vec![signature(ME, "Ada"), signature(WORK, "Work")]);
    let kept: Vec<_> = s.mailbox.account(account).unwrap().server_signatures.taken.iter().map(|x| x.email.as_str()).collect();
    assert_eq!(kept, [ME, WORK]);

    let (mut s, account) = session();
    for n in 0..MAX_SIGNATURES {
        s.mailbox.signatures.push(Signature::plain_text(format!("S{n}"), "x"));
    }
    super::take(&mut s.mailbox, account, &[signature(ME, "Ada")]);
    assert!(!s.mailbox.account(account).unwrap().server_signatures.read, "asked for again");
    s.mailbox.signatures.pop();
    super::take(&mut s.mailbox, account, &[signature(ME, "Ada")]);
    assert_eq!(plain(&s, MINE), "Ada");
    // Full, but with nothing that found no room: not asked for at every run.
    for listed in [vec![], vec![signature(ME, "Ada L.")]] {
        super::take(&mut s.mailbox, account, &listed);
        assert!(s.mailbox.signatures.len() == MAX_SIGNATURES && s.mailbox.account(account).unwrap().server_signatures.read);
    }
    assert_eq!(plain(&s, MINE), "Ada L.");
    // Nor when what the server has is more than a signature holds: it has its room.
    super::take(&mut s.mailbox, account, &[IdentitySignature { text: String::new(), ..signature(ME, &"x".repeat(10_001)) }]);
    assert!(s.mailbox.account(account).unwrap().server_signatures.read);
    assert_eq!(plain(&s, MINE), "Ada L.");
}

#[test]
fn long_addresses_alike_at_the_start_and_addresses_past_the_most_cost_no_signature() {
    let (mut s, account) = session();
    let long = |end: &str| format!("{}@{}.example", "a".repeat(60), "b".repeat(60) + end);
    let listed: Vec<_> = [long("c"), long("d")].into();
    let a = s.mailbox.account_mut(account).unwrap();
    a.sender_addresses = listed.iter().map(|email| SenderAddress { email: email.clone(), ..Default::default() }).collect();
    // (Those the account doesn't have are no reason to pass over its own.)
    let mut signatures: Vec<_> = (0..MAX_SENDER_ADDRESSES).map(|n| signature(&format!("no{n}@example.org"), "No")).collect();
    signatures.extend(listed.iter().map(|email| signature(email, &email[email.len() - 9..])));
    let names = super::take(&mut s.mailbox, account, &signatures);
    assert_eq!(names.iter().map(|name| plain(&s, name)).collect::<Vec<_>>(), ["c.example", "d.example"]);
    assert!(names[0].ends_with(" (JMAP)") && names[1].ends_with(" (JMAP 2)"), "{names:?}");
}
