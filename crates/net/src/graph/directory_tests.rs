// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The people of the owner's organisation, looked up while a name is typed (#2886).

use proptest::prelude::*;
use serde_json::{Value, json};

use super::directory::{find_people_at, people_of};
use super::{MAX_SUGGESTED, MAX_TYPED, People, search_text};
use crate::NetError;
use crate::fake::{FakeHttp, json_answer};

const TOKEN: &str = "graph.acc-ess_tok.en-0123456789";

fn person(name: &str, addresses: &[&str]) -> Value {
    let scored: Vec<Value> = addresses.iter().map(|a| json!({"address": a, "relevanceScore": 8.0})).collect();
    json!({"id": "p", "displayName": name, "scoredEmailAddresses": scored, "personType": {"class": "Person", "subclass": "OrganizationUser"}})
}

fn answer(people: Vec<Value>) -> Value {
    json!({"@odata.context": "https://graph.example.org/v1.0/$metadata#users('ada')/people", "value": people})
}

/// The query of the request line `GET <path>?<query> HTTP/1.1`, its names and values decoded.
fn query_of(request: &str) -> Vec<(String, String)> {
    let line = request.lines().next().unwrap_or_default();
    let target = line.split(' ').nth(1).unwrap_or_default();
    let (_, query) = target.split_once('?').unwrap_or_default();
    crate::http::pairs(query)
}

#[test]
fn the_people_a_name_could_be_are_asked_of_the_organisation() {
    let people = vec![
        person("Ada Lovelace", &["ada@example.org"]),
        json!({"displayName": "Analytics Team", "scoredEmailAddresses": [{"address": "analytics@example.org"}],
               "personType": {"class": "Group", "subclass": "PublicDistributionList"}}),
        person("Adam Smith", &["adam.smith@example.org", "adam@other.example"]),
    ];
    let server = FakeHttp::answering(json_answer("200 OK", &answer(people).to_string()));
    let found = find_people_at(&server.url(""), TOKEN, "  ada ", 6).unwrap();
    // Each with the name the organisation gives, at the first address that is one, in its order.
    let shown: Vec<(&str, &str)> = found.people.iter().map(|a| (a.name.as_str(), a.email.as_str())).collect();
    assert_eq!(shown, [("Ada Lovelace", "ada@example.org"), ("Analytics Team", "analytics@example.org"), ("Adam Smith", "adam.smith@example.org")]);
    // Three when six were asked for, and no page after them: all there are.
    assert!(!found.more);
    // One GET of the owner's people, with the token, searching the directory too, for the start
    // of the name in quotes, no more than asked for, and only the fields that are used.
    assert_eq!(server.asked(), 1);
    let request = server.request(0);
    assert!(request.starts_with("GET /v1.0/me/people?"), "{request}");
    assert!(request.contains(&format!("Authorization: Bearer {TOKEN}\r\n")), "{request}");
    assert!(request.contains("X-PeopleQuery-QuerySources: Mailbox,Directory\r\n"), "{request}");
    let query = query_of(&request);
    let value = |name: &str| query.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
    assert_eq!(value("$search"), Some("\"ada\""));
    assert_eq!(value("$top"), Some("6"));
    assert_eq!(value("$select"), Some("displayName,scoredEmailAddresses"));
}

#[test]
fn nothing_is_asked_when_nothing_of_the_name_is_left() {
    for typed in ["", "   ", "\"\"", "\\", "\u{200b}\u{feff}", "\r\n\t"] {
        let server = FakeHttp::answering(json_answer("200 OK", &answer(vec![person("Ada", &["ada@example.org"])]).to_string()));
        assert_eq!(find_people_at(&server.url(""), TOKEN, typed, 6).unwrap(), People::default(), "{typed:?}");
        assert_eq!(server.asked(), 0, "{typed:?}");
    }
    // What is sent can't end the search's own quotes, nor escape them, nor run to another line.
    assert_eq!(search_text("ad\"a OR \\x\r\nBcc: y").as_deref(), Some("ada OR x Bcc: y"));
    assert_eq!(search_text(&"a".repeat(500)).map(|s| s.chars().count()), Some(MAX_TYPED));
}

#[test]
fn no_more_are_asked_for_than_the_most_there_may_be() {
    let server = FakeHttp::answering(json_answer("200 OK", &answer(Vec::new()).to_string()));
    find_people_at(&server.url(""), TOKEN, "ada", 10_000).unwrap();
    let query = query_of(&server.request(0));
    assert!(query.contains(&("$top".to_string(), MAX_SUGGESTED.to_string())), "{query:?}");
    let server = FakeHttp::answering(json_answer("200 OK", &answer(Vec::new()).to_string()));
    find_people_at(&server.url(""), TOKEN, "ada", 0).unwrap();
    assert!(query_of(&server.request(0)).contains(&("$top".to_string(), "1".to_string())));
}

#[test]
fn hostile_people_are_left_out_and_cleaned() {
    let people = vec![
        // No address at all, addresses that aren't one, and one that would carry a header.
        json!({"displayName": "Nobody"}),
        json!({"displayName": "Nobody", "scoredEmailAddresses": "ada@example.org"}),
        person("Nobody", &["", "not an address", "a@b", "ada@example.org\r\nBcc: eve@example.org", "jos\u{e9}@example.org"]),
        person("Nobody", &[&format!("{}@example.org", "a".repeat(300))]),
        // The second address is the first good one.
        person("Bea\u{0}\u{202e} Smith\r\n", &["<bea@example.org>", "bea@example.org"]),
        // The same address again, in other letters: suggested once.
        person("Bea Again", &["BEA@example.org"]),
        // A name that only says the address is none.
        person("cy@example.org", &["cy@example.org"]),
        // Not a person at all.
        json!("dee@example.org"),
        json!(null),
        json!([{"address": "eve@example.org"}]),
    ];
    let found = people_of(&answer(people), 10).people;
    let shown: Vec<(&str, &str)> = found.iter().map(|a| (a.name.as_str(), a.email.as_str())).collect();
    assert_eq!(shown, [("Bea Smith", "bea@example.org"), ("", "cy@example.org")]);
    // Names are capped.
    let long = people_of(&answer(vec![person(&"N".repeat(10_000), &["n@example.org"])]), 10).people;
    assert!(long.first().is_some_and(|a| a.name.chars().count() <= 128));
    // No more than asked for, whatever the answer holds.
    let many: Vec<Value> = (0..1000).map(|i| person("P", &[&format!("p{i}@example.org")])).collect();
    assert_eq!(people_of(&answer(many), 7).people.len(), 7);
    // An answer that isn't a list of people is none, and says nothing of how many there are.
    for odd in [json!({}), json!({"value": null}), json!({"value": "x"}), json!({"value": {"a": 1}}), json!([])] {
        let read = people_of(&odd, 10);
        assert!(read.people.is_empty() && read.more, "{odd}");
    }
}

/// Whether an answer is all there are goes by what Graph sent, not by who of it could be shown: a
/// list as long as was asked for may go on, though people were left out of it (#2886 review).
#[test]
fn an_answer_as_long_as_was_asked_for_may_have_more_whoever_is_left_out() {
    let six = |bad: usize| -> Vec<Value> {
        (0..6).map(|i| if i < bad { json!({"displayName": "No address"}) } else { person("P", &[&format!("p{i}@example.org")]) }).collect()
    };
    // Six of six, all of them good: there may be more.
    let full = people_of(&answer(six(0)), 6);
    assert_eq!((full.people.len(), full.more), (6, true));
    // Six of six, one with no address and one named twice: five, then four, are shown, and there
    // may still be more.
    let one_out = people_of(&answer(six(1)), 6);
    assert_eq!((one_out.people.len(), one_out.more), (5, true));
    let mut twice = six(1);
    twice[5] = person("P again", &["P4@example.org"]);
    let two_out = people_of(&answer(twice), 6);
    assert_eq!((two_out.people.len(), two_out.more), (4, true));
    // Five of six: all there are.
    let mut five = six(0);
    five.pop();
    let short = people_of(&answer(five.clone()), 6);
    assert_eq!((short.people.len(), short.more), (5, false));
    // Unless the answer names a page after them.
    let mut paged = answer(five);
    paged["@odata.nextLink"] = json!("https://graph.example.org/v1.0/me/people?$skip=5");
    assert!(people_of(&paged, 6).more);
    // Nobody at all is all there are.
    let none = people_of(&answer(Vec::new()), 6);
    assert!(none.people.is_empty() && !none.more);
    // (Nothing of who in its `Debug` output.)
    let shown = format!("{full:?}");
    assert!(!shown.contains("example.org") && shown.contains('6'), "{shown}");
}

#[test]
fn a_refusal_says_what_and_nothing_that_was_typed() {
    let body = json!({"error": {"code": "ErrorAccessDenied", "message": "Access is denied for adalovelace"}}).to_string();
    let server = FakeHttp::answering(json_answer("403 Forbidden", &body));
    let e = find_people_at(&server.url(""), TOKEN, "adalovelace", 6).unwrap_err();
    assert!(matches!(e, NetError::Forbidden(_)), "{e:?}");
    let said = e.to_string();
    assert!(said.contains("look people up"), "{said}");
    assert!(!said.contains("adalovelace") && !said.contains(TOKEN), "{said}");
    // An answer that isn't JSON is an error, not a list.
    let server = FakeHttp::answering(json_answer("200 OK", "<html>"));
    assert!(find_people_at(&server.url(""), TOKEN, "ada", 6).is_err());
}

proptest! {
    #[test]
    fn any_answer_reads_without_harm(body in proptest::collection::vec(any::<u8>(), 0..2048), most in 0usize..40) {
        let json = serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
        let found = people_of(&json, most).people;
        prop_assert!(found.len() <= most);
        for a in found {
            prop_assert!(mailcraft_model::mailbox_address(&a.email).as_deref() == Some(a.email.as_str()));
            prop_assert!(!a.name.chars().any(char::is_control));
        }
    }

    #[test]
    fn what_is_sent_stays_inside_its_quotes(typed in "\\PC*") {
        if let Some(sent) = search_text(&typed) {
            prop_assert!(!sent.is_empty() && sent.chars().count() <= MAX_TYPED);
            prop_assert!(!sent.contains(['"', '\\']) && !sent.chars().any(char::is_control));
        }
    }
}
