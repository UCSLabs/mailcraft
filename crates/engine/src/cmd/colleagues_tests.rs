// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Recipient suggestions beside the organisation's address list (#3181): who has left is left out,
//! who is there is offered though never written to, and a list that isn't whole and fresh leaves
//! nobody out.

use std::collections::HashSet;
use std::sync::Arc;

use mailcraft_model::auth_results::AUTH_AS;
use mailcraft_model::sync::{DirectoryKind, DirectoryPerson, EwsAddressList};
use mailcraft_model::{AccountKind, Address, Contact, FolderKind, Labeled, Mailbox, Message};
use mailcraft_time::{Date, DateTime};
use proptest::prelude::*;
use serde_json::json;

use super::colleagues::{Asked, Colleagues, Held};
use super::compose::{Suggestion, Typed, missing_from, suggest, suggest_beside};
use crate::Session;

const DAY: i64 = 86_400;

fn now() -> i64 {
    DateTime::new(Date::new(2026, 10, 14).unwrap(), 16, 0, 0).unwrap().to_timestamp(0)
}

/// A mailbox on the organisation's own Exchange server.
fn session() -> Session {
    let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@example.org");
    mailbox.accounts[0].kind = AccountKind::Exchange;
    Session::at(mailbox, now(), 0)
}

fn person(name: &str, email: &str) -> DirectoryPerson {
    DirectoryPerson { name: name.into(), email: email.into(), kind: DirectoryKind::Mailbox, ..Default::default() }
}

fn list(people: Vec<DirectoryPerson>, more: bool) -> EwsAddressList {
    let mut people: Vec<_> = people.into_iter().filter_map(DirectoryPerson::checked).map(Arc::new).collect();
    people.sort_by_key(|p| p.name.to_lowercase());
    EwsAddressList { name: "Address list".into(), sequence: 1, people, more, own_addresses: None }
}

/// A list whose server says that nobody has an address of Alan's, Zoe's and the like.
fn held(people: Vec<DirectoryPerson>) -> Vec<Held> {
    let names = ["alan", "alerts", "gone", "gone0", "gone1", "gone2", "gone3", "gone4", "zoe"];
    let nobodys = ["example.org", "other.example", "second.example"].iter().flat_map(|at| names.map(|name| format!("{name}@{at}")));
    let asked = Arc::new(Asked { exist: HashSet::new(), asked: nobodys.collect() });
    vec![Held { list: Arc::new(Colleagues::new(&list(people, false))), fresh: true, asked }]
}

/// The staff's list, whose server said of `asked` whether somebody has them: those of `exist`.
fn asked(asked: &[&str], exist: &[&str]) -> Vec<Held> {
    let set = |all: &[&str]| all.iter().map(|a| (*a).to_string()).collect();
    held(staff()).into_iter().map(|h| Held { asked: Arc::new(Asked { exist: set(exist), asked: set(asked) }), ..h }).collect()
}

/// Avery, Ada (who was `a.byron@` once) and the staff list; a partner's contact.
fn staff() -> Vec<DirectoryPerson> {
    vec![
        person("Avery Quinn", "avery@example.org"),
        DirectoryPerson { other_addresses: vec!["A.Byron@example.org".into()], ..person("Ada Lovelace", "ada@example.org") },
        DirectoryPerson { kind: DirectoryKind::List, ..person("All Staff", "staff@example.org") },
        DirectoryPerson { kind: DirectoryKind::Contact, ..person("Grace Hopper", "grace@partner.example") },
    ]
}

fn message(s: &mut Session, kind: FolderKind, from: &str, to: &str, date: i64) -> Message {
    let account = s.mailbox.accounts[0].id;
    let folder = s.mailbox.folder_of_kind(account, kind).unwrap();
    Message { account, folder, from: Address::new("", from), to: vec![Address::new("", to)], date, subject: "x".into(), ..Default::default() }
}

/// A message sent to `email`, `days` days ago.
fn sent(s: &mut Session, email: &str, days: i64) {
    let m = message(s, FolderKind::Sent, "avery@example.org", email, now() - days * DAY);
    s.mailbox.add_message(m).unwrap();
}

/// A message from `email`, `days` days ago, which the server stamped as `auth_as`.
fn came(s: &mut Session, kind: FolderKind, email: &str, days: i64, auth_as: &str) {
    let m = message(s, kind, email, "avery@example.org", now() - days * DAY);
    s.mailbox.add_message(Message { uid: 7, fresh_stamps: true, headers: vec![(AUTH_AS.into(), auth_as.into())], ..m }).unwrap();
}

fn emails(found: Vec<Suggestion>) -> Vec<String> {
    found.into_iter().map(|x| x.email).collect()
}

fn found(s: &Session, q: &str, lists: &[Held]) -> Vec<String> {
    emails(suggest_beside(s, q, 20, lists))
}

#[test]
fn somebody_who_has_left_is_not_suggested() {
    let mut s = session();
    sent(&mut s, "alan@example.org", 3);
    sent(&mut s, "ada@example.org", 200);
    s.mailbox.add_contact(Contact { display_name: "Alan T".into(), emails: vec![Labeled::new("work", "alan@example.org")], ..Default::default() });
    assert_eq!(found(&s, "a", &held(staff())), ["ada@example.org", "staff@example.org", "avery@example.org"], "Alan isn't in the list");
    // Without the list he is, and to a script or an agent, which are told nothing of it.
    assert_eq!(emails(suggest(&s, "alan", 20)), ["alan@example.org"]);
    let mut s = s;
    let answer = s.run("compose.suggest", &json!({"query": "alan"})).unwrap();
    assert_eq!(answer["suggestions"][0]["email"], "alan@example.org");
}

#[test]
fn an_old_address_of_somebody_who_is_there_is_theirs() {
    let mut s = session();
    sent(&mut s, "a.byron@example.org", 3);
    // By the name the list has for it, too, and once: not under the main address as well.
    let all = suggest_beside(&s, "love", 20, &held(staff()));
    assert_eq!(all, [Suggestion { name: "Ada Lovelace".into(), email: "a.byron@example.org".into(), contact: false, external: false }]);
}

#[test]
fn a_colleague_never_written_to_comes_after_everybody_who_was() {
    let mut s = session();
    sent(&mut s, "adam@elsewhere.example", 900);
    let all = suggest_beside(&s, "ad", 20, &held(staff()));
    assert_eq!(all[0].email, "adam@elsewhere.example");
    assert_eq!(all[1], Suggestion { name: "Ada Lovelace".into(), email: "ada@example.org".into(), contact: false, external: false });
    assert_eq!(all.len(), 2);
    // A distribution list, and a contact of the organisation's outside it.
    assert_eq!(found(&s, "all st", &held(staff())), ["staff@example.org"]);
    assert_eq!(found(&s, "hopp", &held(staff())), ["grace@partner.example"]);
    // Written to once, she is ranked as anybody is, with the list's name.
    sent(&mut s, "ada@example.org", 1);
    let all = suggest_beside(&s, "ad", 20, &held(staff()));
    assert_eq!((all[0].name.as_str(), all[0].email.as_str()), ("Ada Lovelace", "ada@example.org"));
}

#[test]
fn a_contacts_name_stands_over_the_lists() {
    let mut s = session();
    s.mailbox.add_contact(Contact { display_name: "Countess".into(), emails: vec![Labeled::new("work", "ada@example.org")], ..Default::default() });
    let all = suggest_beside(&s, "ada", 20, &held(staff()));
    assert_eq!(all, [Suggestion { name: "Countess".into(), email: "ada@example.org".into(), contact: true, external: false }]);
}

#[test]
fn a_mailbox_hidden_from_the_list_is_suggested_while_mail_comes_from_it() {
    let hidden = "alerts@example.org";
    let offered = |kind: FolderKind, days: i64, stamp: &str| {
        let mut s = session();
        sent(&mut s, hidden, 300);
        came(&mut s, kind, hidden, days, stamp);
        !found(&s, "alerts", &held(staff())).is_empty()
    };
    assert!(offered(FolderKind::Inbox, 89, "Internal"));
    assert!(!offered(FolderKind::Inbox, 91, "Internal"), "too long ago");
    assert!(!offered(FolderKind::Inbox, 5, "Anonymous"), "from outside: the From is anybody's to write");
    assert!(!offered(FolderKind::Junk, 5, "Internal"), "Junk E-mail never counts");
    // A forged one after a real one takes nothing away.
    let mut s = session();
    came(&mut s, FolderKind::Inbox, hidden, 5, "Internal");
    came(&mut s, FolderKind::Inbox, hidden, 1, "Anonymous");
    assert_eq!(found(&s, "alerts", &held(staff())), [hidden]);
    // Nor do many.
    for _ in 0..400 {
        came(&mut s, FolderKind::Inbox, hidden, 1, "Anonymous");
    }
    assert_eq!(found(&s, "alerts", &held(staff())), [hidden]);
    // The one kept of many is the latest, whatever the order they were added here in.
    let mut s = session();
    sent(&mut s, hidden, 300);
    came(&mut s, FolderKind::Inbox, hidden, 5, "Internal");
    came(&mut s, FolderKind::Inbox, hidden, 80, "Internal");
    for _ in 0..200 {
        came(&mut s, FolderKind::Inbox, hidden, 1, "Anonymous");
    }
    assert_eq!(found(&s, "alerts", &held(staff())), [hidden]);
    s.clock.now = Some(now() + 20 * DAY);
    assert_eq!(found(&s, "alerts", &held(staff())), [hidden]);
}

/// Mail came from more addresses than are kept track of: nobody is left out for what wasn't noted.
#[test]
fn an_address_whose_mail_there_was_no_room_to_note_stays() {
    let mut s = session();
    sent(&mut s, "alerts@example.org", 300);
    sent(&mut s, "gone@example.org", 300);
    came(&mut s, FolderKind::Inbox, "gone@example.org", 5, "Anonymous");
    for n in 0..super::compose::MAX_SUGGEST_TRACKED {
        came(&mut s, FolderKind::Inbox, &format!("n{n}@elsewhere.example"), 5, "Anonymous");
    }
    came(&mut s, FolderKind::Inbox, "alerts@example.org", 5, "Internal");
    assert_eq!(found(&s, "alerts", &held(staff())), ["alerts@example.org"]);
    assert!(found(&s, "gone", &held(staff())).is_empty(), "its mail was noted");
}

/// A contact whom only the list has under the name typed isn't cut off with those known from the
/// list alone.
#[test]
fn a_contact_the_list_names_otherwise_comes_before_the_rest_of_it() {
    let mut s = session();
    let mut people = staff();
    people.extend((0..30).map(|n| person(&format!("Alice {n:02}"), &format!("alice{n}@example.org"))));
    people.push(person("Alice Zane", "az@example.org"));
    let emails = vec![Labeled::new("work", "az@example.org")];
    s.mailbox.add_contact(Contact { display_name: "Manager".into(), favorite: true, emails, ..Default::default() });
    assert_eq!(suggest_beside(&s, "alice", 1, &held(people.clone()))[0].email, "az@example.org");
    // Also when the contact has them under another of their addresses.
    if let Some(zane) = people.last_mut() {
        (zane.email, zane.other_addresses) = ("alice.zane@example.org".into(), vec!["az@example.org".into()]);
    }
    let first = suggest_beside(&s, "alice", 1, &held(people)).remove(0);
    assert_eq!((first.email.as_str(), first.name.as_str()), ("alice.zane@example.org", "Manager"));
}

/// A mailbox can be hidden from the list: an address is left out once the server has said that nobody
/// has it, and not before.
#[test]
fn an_address_stays_until_the_server_says_that_nobody_has_it() {
    let mut s = session();
    sent(&mut s, "Alerts@example.org", 3);
    let alerts = "alerts@example.org";
    assert_eq!(found(&s, "alerts", &asked(&[alerts], &[alerts])), ["Alerts@example.org"], "it exists");
    assert!(found(&s, "alerts", &asked(&[alerts], &[])).is_empty(), "it doesn't");
    assert_eq!(found(&s, "alerts", &asked(&[], &[])), ["Alerts@example.org"], "still to be asked, or it can't say");
}

/// The server is asked about the addresses that would be left out for the list, and no other.
#[test]
fn only_addresses_about_to_be_left_out_are_asked_about() {
    let mut s = session();
    for to in ["gone@example.org", "ada@example.org", "A.Byron@example.org", "zoe@elsewhere.example", "zoe@partner.example", "avery@example.org"] {
        sent(&mut s, to, 3);
    }
    sent(&mut s, "Alerts@example.org", 3);
    sent(&mut s, "alerts@example.org", 4);
    sent(&mut s, "writes@example.org", 3);
    came(&mut s, FolderKind::Inbox, "writes@example.org", 5, "Internal");
    came(&mut s, FolderKind::Junk, "junk@example.org", 5, "Anonymous");
    s.mailbox.add_contact(Contact { display_name: "Alan T".into(), emails: vec![Labeled::new("work", "Alan@example.org")], ..Default::default() });
    let missing = |lists: &[Held]| missing_from(&s, &lists[0], lists);
    assert_eq!(missing(&held(staff())), ["alerts@example.org", "gone@example.org", "alan@example.org"], "written to most first");
    // What was said before changes nothing, and a list that says nothing of who is missing asks nothing.
    assert_eq!(missing(&asked(&["gone@example.org"], &["alerts@example.org"])).len(), 3);
    assert!(missing(&held(staff()).into_iter().map(|h| Held { fresh: false, ..h }).collect::<Vec<_>>()).is_empty());
    // Another list has one of them.
    let both = [held(staff()), held(vec![person("Gone", "gone@example.org")])].concat();
    assert_eq!(missing(&both), ["alerts@example.org", "alan@example.org"]);
}

#[test]
fn only_a_whole_fresh_list_with_somebody_in_it_leaves_anybody_out() {
    let mut s = session();
    sent(&mut s, "alan@example.org", 3);
    let with =
        |list: EwsAddressList, fresh: bool| found(&s, "al", &[Held { list: Arc::new(Colleagues::new(&list)), fresh, ..held(staff()).remove(0) }]);
    assert_eq!(with(list(staff(), false), true), ["staff@example.org"]);
    for (what, given, fresh) in [("cut short", list(staff(), true), true), ("stale", list(staff(), false), false)] {
        assert_eq!(with(given, fresh), ["alan@example.org", "staff@example.org"], "{what}: it still says who is there");
    }
    assert_eq!(with(list(Vec::new(), false), true), ["alan@example.org"], "empty");
    assert_eq!(found(&s, "al", &[]), ["alan@example.org"], "none held");
}

#[test]
fn a_list_speaks_for_the_organisations_domains_it_covers_and_no_other() {
    let mut s = session();
    // Another account, of another organisation, whose list isn't held; and a partner, at whose
    // domain the list has a contact.
    let other = s
        .run("account.add", &json!({"email": "avery@other.example", "imap": {"host": "imap.other.example"}, "smtp": {"host": "smtp.other.example"}}));
    other.unwrap();
    for to in ["zoe@example.org", "zoe@other.example", "zoe@partner.example", "zoe@elsewhere.example"] {
        sent(&mut s, to, 3);
    }
    let rest = ["zoe@elsewhere.example", "zoe@other.example", "zoe@partner.example"];
    assert_eq!(found(&s, "zoe", &held(staff())), rest);
    // With the other organisation's list held as well, each speaks for its own.
    let both = [held(staff()), held(vec![person("Zoe", "zoe@other.example")])].concat();
    assert_eq!(
        found(&s, "zoe", &both),
        ["zoe@elsewhere.example", "zoe@partner.example", "zoe@other.example"],
        "with a name, and so after those without"
    );
    let both = [held(staff()), held(vec![person("Yan", "yan@other.example")])].concat();
    assert_eq!(found(&s, "zoe", &both), ["zoe@elsewhere.example", "zoe@partner.example"]);
    // In either list is enough.
    let both = [held(staff()), held(vec![person("Yan", "yan@example.org"), person("Zoe", "zoe@example.org")])].concat();
    assert!(found(&s, "zoe", &both).contains(&"zoe@example.org".to_string()));
}

/// A domain the owner added to the organisation's (Your Organisation) is one of them here too.
#[test]
fn a_domain_the_owner_added_is_the_organisations() {
    let mut s = session();
    sent(&mut s, "zoe@second.example", 3);
    let lists = held([staff(), vec![person("Yan", "yan@second.example")]].concat());
    assert_eq!(found(&s, "zoe", &lists), ["zoe@second.example"], "not known to be the organisation's");
    s.mailbox.organisation_domains = vec!["second.example".into()];
    assert!(found(&s, "zoe", &lists).is_empty(), "and the list doesn't have them");
}

#[test]
fn the_owners_own_address_is_never_taken_for_somebody_who_left() {
    let s = session();
    assert_eq!(found(&s, "avery", &held(vec![person("Ada Lovelace", "ada@example.org")])), ["avery@example.org"]);
    // Nor one that only the server says the mailbox takes mail at, though it says that nobody has it
    // (#3199 review).
    let mut s = session();
    sent(&mut s, "gone@example.org", 3);
    let lists = held(vec![person("Ada Lovelace", "ada@example.org")]);
    assert!(found(&s, "gone", &lists).is_empty(), "somebody who left");
    s.mailbox.accounts[0].server_addresses = Some(vec!["gone@example.org".into()]);
    assert_eq!(found(&s, "gone", &lists), ["gone@example.org"]);
    assert!(missing_from(&s, &lists[0], &lists).is_empty(), "and nobody is asked about it");
}

#[test]
fn the_places_are_filled_from_below_when_somebody_is_left_out() {
    let mut s = session();
    for n in 0..5 {
        sent(&mut s, &format!("gone{n}@example.org"), 1);
    }
    let people: Vec<_> = (0..9).map(|n| person(&format!("Gonzalo {n}"), &format!("g{n}@example.org"))).collect();
    let all = emails(suggest_beside(&s, "gon", 3, &held(people)));
    assert_eq!(all, ["g0@example.org", "g1@example.org", "g2@example.org"], "by name");
}

#[test]
fn a_bounced_address_comes_last_unless_a_fresh_list_has_it() {
    let mut s = session();
    sent(&mut s, "love@elsewhere.example", 200);
    let m = message(&mut s, FolderKind::Sent, "avery@example.org", "a.byron@example.org", now() - 5 * DAY);
    let to = vec![Address::new("Ada Lovelace", "a.byron@example.org")];
    s.mailbox.add_message(Message { message_id: "m1@example.org".into(), to, ..m }).unwrap();
    let status = "Reporting-MTA: dns; mx.example.org\n\nFinal-Recipient: rfc822; a.byron@example.org\nAction: failed\nStatus: 5.1.1\n";
    let m = message(&mut s, FolderKind::Inbox, "postmaster@example.org", "avery@example.org", now() - 4 * DAY);
    let part = mailcraft_model::Attachment::new("status.txt", "message/delivery-status", status.as_bytes().to_vec());
    s.mailbox.add_message(Message { in_reply_to: "m1@example.org".into(), attachments: vec![part], ..m }).unwrap();
    // The server's own list has it as Ada's: in its place, and she isn't there twice.
    assert_eq!(found(&s, "love", &held(staff())), ["a.byron@example.org", "love@elsewhere.example"]);
    // One not confirmed lately doesn't stand over the report: her other address goes before it.
    let stale: Vec<Held> = held(staff()).into_iter().map(|h| Held { fresh: false, ..h }).collect();
    assert_eq!(found(&s, "love", &stale), ["love@elsewhere.example", "ada@example.org", "a.byron@example.org"]);
}

/// What a list is asked is what [`Typed::fits`] says, person by person.
#[test]
fn a_list_is_searched_as_names_are_compared() {
    let people = list(
        vec![
            person("Gvozdar Straße", "g1@example.org"),
            person("O'Neil, Anna-Maria", "am@example.org"),
            person("ada", "zz@example.org"),
            person("Zed (Zed) Zed", "z@example.org"),
            person("", "noname@example.org"),
        ],
        false,
    );
    let c = Colleagues::new(&people);
    for q in [
        "g",
        "stras",
        "straß",
        "neil anna",
        "anna",
        "maria o",
        "o'n",
        "o'neil, a",
        "zed zed z",
        "zed zed zed zed",
        "z",
        "noname@",
        "am@ex",
        "x",
        " Ada ",
        "(",
    ] {
        let typed = Typed::new(q).unwrap();
        let mut got = std::collections::BTreeSet::new();
        c.matching(&typed, |at| {
            got.insert(c.person(at).unwrap().email.clone());
        });
        let want: std::collections::BTreeSet<_> = people.people.iter().filter(|p| typed.fits(&p.name, &p.email)).map(|p| p.email.clone()).collect();
        assert_eq!(got, want, "{q}");
    }
}

#[test]
fn who_is_in_it_is_not_in_its_debug_text() {
    let said = format!("{:?}", held(staff()));
    assert!(said.contains("people: 4"));
    assert!(!said.to_lowercase().contains("ada") && !said.contains("example.org"), "{said}");
    let said = format!("{:?}", asked(&["gone@example.org"], &["gone@example.org"]));
    assert!(said.contains("exist: 1") && !said.contains("gone"), "{said}");
    // Nor are the other addresses in what is given on of a person.
    let ada = staff().into_iter().find(|p| !p.other_addresses.is_empty()).unwrap();
    assert!(!serde_json::to_string(&ada).unwrap().to_lowercase().contains("byron"));
}

/// A list as large as one is kept is asked well within a frame.
#[test]
fn the_largest_list_is_asked_quickly() {
    let people = (0..200_000)
        .map(|n| {
            let other = vec![format!("p{n}@old.example.org")];
            DirectoryPerson { other_addresses: other, ..person(&format!("Person {n} Surname{}", n % 997), &format!("person{n}@example.org")) }
        })
        .collect();
    let begun = std::time::Instant::now();
    let lists = held(people);
    let laid = begun.elapsed();
    let mut s = session();
    for n in 0..2_000 {
        sent(&mut s, &format!("person{n}@example.org"), n % 300);
        sent(&mut s, &format!("gone{n}@example.org"), n % 300);
    }
    let _ = found(&s, "p", &lists);
    let mut worst = std::time::Duration::ZERO;
    for q in ["p", "person 1", "surname5", "gone", "person199999@", "nobody"] {
        let begun = std::time::Instant::now();
        let _ = suggest_beside(&s, q, 6, &lists);
        let _ = missing_from(&s, &lists[0], &lists);
        println!("{q}: {:?} (without a list {:?})", begun.elapsed(), {
            let begun = std::time::Instant::now();
            let _ = suggest(&s, q, 6);
            begun.elapsed()
        });
        worst = worst.max(begun.elapsed());
    }
    println!("laid out in {laid:?}");
    // (Far above what it takes, for a busy machine and an unoptimised build.)
    assert!(worst < std::time::Duration::from_secs(5), "{worst:?}");
}

proptest! {
    #[test]
    fn any_list_and_anything_typed_is_searched_as_names_are_compared(
        names in prop::collection::vec(("[a-cA-C é'ßĳ-]{0,12}", "[a-c]{1,4}"), 0..12),
        q in "[a-cA-C é'ß@-]{1,6}",
    ) {
        let people = list(names.iter().map(|(name, at)| person(name, &format!("{at}@example.org"))).collect(), false);
        let c = Colleagues::new(&people);
        if let Some(typed) = Typed::new(&q) {
            let mut got = vec![false; people.people.len()];
            c.matching(&typed, |at| got[at as usize] = true);
            let want: Vec<bool> = people.people.iter().map(|p| typed.fits(&p.name, &p.email)).collect();
            prop_assert_eq!(got, want);
        }
    }
}
