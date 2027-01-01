// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use mailcraft_model::{Contact, ContactGroup, Labeled, Mailbox};
use serde_json::{Value, json};

use crate::Session;

fn run(s: &mut Session, id: &str, v: Value) -> Value {
    s.run(id, &v).unwrap_or_else(|e| panic!("{id} {v}: {e}"))
}

fn with_ada() -> (Session, u64) {
    let mut s = Session::new(Mailbox::default());
    let ada = run(
        &mut s,
        "people.new",
        json!({"first": "Ada", "emails": [{"label": "", "value": "ada@example.org"}, {"label": "", "value": "ada@work.example"}]}),
    );
    let id = ada["id"].as_u64().unwrap();
    (s, id)
}

#[test]
fn a_group_is_made_changed_deleted_and_undone() {
    let (mut s, ada) = with_ada();
    let made = run(&mut s, "people.newGroup", json!({"name": " Family ", "members": [ada, "Bo <bo@example.org>", "BO@example.org"]}));
    assert_eq!(made["members"], 2, "each address once");
    let id = made["id"].as_u64().unwrap();
    let listed = run(&mut s, "people.groups", json!({}));
    assert_eq!(
        listed["groups"],
        json!([{"id": id, "name": "Family", "members": [
            {"contact": ada, "name": "Ada", "email": "ada@example.org"}, {"contact": 0, "name": "Bo", "email": "bo@example.org"}]}])
    );
    run(&mut s, "people.editGroup", json!({"id": id, "name": "Home"}));
    assert_eq!((s.mailbox.contact_groups[0].name.as_str(), s.mailbox.contact_groups[0].members.len()), ("Home", 2), "a new name leaves the members");
    run(&mut s, "people.editGroup", json!({"id": id, "members": [{"contact": ada, "email": "ADA@work.example"}]}));
    assert_eq!(s.mailbox.contact_groups[0].members[0].email, "ada@work.example");
    run(&mut s, "people.deleteGroup", json!({"id": id}));
    assert!(s.mailbox.contact_groups.is_empty() && s.mailbox.contact(ada).is_some());
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.mailbox.contact_groups[0].name, "Home");
}

#[test]
fn what_is_no_member_is_refused_and_changes_nothing() {
    let (mut s, ada) = with_ada();
    let id = run(&mut s, "people.newGroup", json!({"name": "Team", "members": [ada]}))["id"].clone();
    let before = s.mailbox.contact_groups.clone();
    for junk in [
        json!("nobody"),
        json!(999),
        json!(0),
        json!(null),
        json!({"contact": ada, "email": "else@example.org"}),
        json!([ada]),
        json!(""),
        json!("root@localhost"),
        json!(format!("{}@example.org", "a".repeat(320))),
    ] {
        assert!(s.run("people.newGroup", &json!({"name": "X", "members": [junk]})).is_err(), "{junk}");
        assert!(s.run("people.editGroup", &json!({"id": id, "members": [junk]})).is_err(), "{junk}");
    }
    assert!(s.run("people.newGroup", &json!({"name": " "})).is_err());
    assert!(s.run("people.editGroup", &json!({"id": id, "name": ""})).is_err());
    assert!(s.run("people.newGroup", &json!({"name": "X", "members": vec![ada; 1001]})).is_err());
    assert!(s.run("people.deleteGroup", &json!({})).is_err());
    assert_eq!(s.mailbox.contact_groups, before);
}

#[test]
fn an_agent_s_question_names_the_group_and_who_is_then_in_it() {
    let (mut s, ada) = with_ada();
    let id = run(&mut s, "people.newGroup", json!({"name": "Team", "members": [ada]}))["id"].clone();
    let says = |cmd: &str, v: Value| crate::agent::describe(&s, cmd, &v);
    let changed = says("people.editGroup", json!({"id": id, "members": ["mallory@example.net"]}));
    assert!(changed.contains("Team") && changed.contains("mallory@example.net"), "{changed}");
    assert!(says("people.deleteGroup", json!({"id": id})).contains("Team"));
    // An undo that takes a new group away is a removal, as a contact's is.
    assert_eq!(s.undo_takes(false).1, [format!("contact group {id}")]);
    // So is one that puts back who was in it.
    run(&mut s, "people.editGroup", json!({"id": id, "members": []}));
    assert_eq!(s.undo_takes(false).1, [format!("contact group {id}")]);
}

#[test]
fn a_group_s_name_stands_for_everybody_in_it() {
    let (mut s, ada) = with_ada();
    run(&mut s, "people.newGroup", json!({"name": "Chess Club", "members": [ada, "\"Li, Bo\" <bo@example.org>"]}));
    run(&mut s, "people.newGroup", json!({"name": "Chess, later"}));
    let offered = |s: &Session, typed: &str| super::suggest(s, typed, 3).into_iter().map(|(name, who)| (name, who.len())).collect::<Vec<_>>();
    assert_eq!(offered(&s, "clu"), [("Chess Club".to_string(), 2)], "a word of the name, and none that writes to nobody");
    assert!(offered(&s, "").is_empty() && offered(&s, "bo").is_empty());

    run(&mut s, "account.add", json!({"email": "me@example.org"}));
    let checked = |s: &mut Session, to: &str| {
        run(s, "mail.new", json!({"to": to}));
        let said = run(s, "compose.checkNames", json!({}));
        (s.compose.as_ref().unwrap().to.clone(), said["unresolved"].clone())
    };
    assert_eq!(checked(&mut s, "chess club"), ("Ada <ada@example.org>; \"Li, Bo\" <bo@example.org>".into(), json!([])));
    assert_eq!(checked(&mut s, "Chess").1, json!(["Chess"]), "only the whole name");
    // Who is on the line already isn't put in twice, and a group named twice comes once.
    assert_eq!(checked(&mut s, "Chess Club; ADA@example.org; chess club").0, "\"Li, Bo\" <bo@example.org>; ADA@example.org");
    // A contact of that name could be meant as well: the owner chooses, nobody is put in unasked.
    run(&mut s, "people.new", json!({"first": "Chess", "last": "Club"}));
    assert_eq!(checked(&mut s, "Chess Club").1, json!([]), "one without an address can't be");
    let emails = vec![Labeled::new("", "club@example.org")];
    s.mailbox.add_contact(Contact { display_name: "Chess Club".into(), emails, ..Contact::default() });
    assert_eq!(checked(&mut s, "Chess Club"), ("Chess Club".into(), json!(["Chess Club"])));
    let choices = run(&mut s, "compose.checkNames", json!({}))["choices"].clone();
    assert_eq!((&choices[0]["people"][0]["members"], &choices[0]["people"][1]["email"]), (&json!(2), &json!("club@example.org")));
    let group = json!({"contactGroup": choices[0]["people"][0]["contactGroup"]});
    let said = run(&mut s, "compose.checkNames", json!({"pick": {"Chess Club": group}}));
    assert_eq!(
        (said["unresolved"].clone(), s.compose.as_ref().unwrap().to.as_str()),
        (json!([]), "Ada <ada@example.org>; \"Li, Bo\" <bo@example.org>")
    );
    assert!(s.run("compose.checkNames", &json!({"pick": {"Chess Club": {"contactGroup": 999_999}}})).is_err());
    // One name is one group's; a file can have two.
    let team = run(&mut s, "people.newGroup", json!({"name": "Team", "members": [ada]}))["id"].clone();
    assert!(s.run("people.newGroup", &json!({"name": "TEAM"})).is_err());
    run(&mut s, "people.editGroup", json!({"id": team, "name": "TEAM"}));
    assert_eq!(super::named(&s, " team ").map(|who| who.len()), Some(1));
    let twin = ContactGroup { id: 9_000, ..s.mailbox.contact_groups.last().unwrap().clone() };
    s.mailbox.contact_groups.push(twin);
    assert_eq!(super::named(&s, "team"), Some(vec![]));
    checked(&mut s, "team");
    assert_eq!(run(&mut s, "compose.checkNames", json!({}))["choices"][0]["people"].as_array().map(Vec::len), Some(2), "either can be chosen");
}

#[test]
fn a_member_that_was_merged_or_moved_is_still_that_contact() {
    let (mut s, ada) = with_ada();
    let bo = run(&mut s, "people.new", json!({"first": "Bo", "emails": [{"label": "", "value": "bo@example.org"}]}))["id"].as_u64().unwrap();
    let id = run(&mut s, "people.newGroup", json!({"name": "Team", "members": [bo]}))["id"].as_u64().unwrap();
    run(&mut s, "people.merge", json!({"keep": ada, "others": [bo]}));
    let group = s.mailbox.contact_group(id).unwrap();
    assert_eq!((group.members[0].contact, s.mailbox.group_addresses(group)[0].email.as_str()), (ada, "bo@example.org"));
}

#[test]
fn a_meeting_says_that_a_group_is_too_large_for_it() {
    let (mut s, _) = with_ada();
    let line = |n: usize| (0..n).map(|i| format!("p{i}@example.org")).collect::<Vec<_>>().join("; ");
    let meeting = |n: usize| json!({"title": "All", "start": "2026-11-02T09:00", "end": "2026-11-02T10:00", "attendees": line(n)});
    assert!(s.run("calendar.new", &meeting(501)).unwrap_err().to_string().contains("500"));
    run(&mut s, "calendar.new", meeting(500));
}

/// Whoever goes leaves the address the group wrote to last, not the one it was added with.
#[test]
fn a_contact_that_goes_leaves_its_newest_address() {
    for merged in [false, true] {
        let (mut s, ada) = with_ada();
        let bo = run(&mut s, "people.new", json!({"first": "Bo", "emails": [{"label": "", "value": "old@example.org"}]}))["id"].as_u64().unwrap();
        let id = run(&mut s, "people.newGroup", json!({"name": "Team", "members": [bo]}))["id"].as_u64().unwrap();
        run(&mut s, "people.edit", json!({"id": bo, "emails": [{"label": "", "value": "new@example.org"}]}));
        if merged {
            run(&mut s, "people.merge", json!({"keep": ada, "others": [bo]}));
        } else {
            run(&mut s, "people.delete", json!({"id": bo}));
        }
        assert_eq!(s.mailbox.group_addresses(s.mailbox.contact_group(id).unwrap())[0].email, "new@example.org", "merged: {merged}");
    }
}

/// A Microsoft account's server is given 500 people of a line: more are refused, not left out.
#[test]
fn a_line_too_long_for_a_microsoft_account_is_refused() {
    let (mut s, _) = with_ada();
    let id = run(&mut s, "account.add", json!({"email": "me@example.org"}))["id"].as_u64().unwrap();
    let line = |n: usize| (0..n).map(|i| format!("p{i}@example.org")).collect::<Vec<_>>().join("; ");
    let sent = |s: &mut Session, n: usize| {
        run(s, "mail.new", json!({"to": line(n), "subject": "All", "body": "Hello"}));
        super::super::compose::build_as(s, s.compose.as_ref().unwrap(), true, None).map(|m| m.to.len()).map_err(|e| e.to_string())
    };
    assert_eq!(sent(&mut s, 501), Ok(501));
    s.mailbox.account_mut(id).unwrap().kind = mailcraft_model::AccountKind::Microsoft;
    assert!(sent(&mut s, 501).unwrap_err().contains("500"));
    assert_eq!(sent(&mut s, 500), Ok(500));
}
