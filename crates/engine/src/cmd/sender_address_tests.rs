// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! "It's them" (#2959): the owner's answer to a sender warning that a message carries the name
//! of someone they know on an address that isn't one of theirs. The address joins that
//! contact's, later mail from it is not warned of, and an undo takes it away again; never for
//! an agent, the owner's own name, or a message warned of for anything else.
//!
//! The people, hosts and addresses are invented.

use mailcraft_model::sync::{FolderDelta, SyncResult};
use mailcraft_model::{Address, FolderKind, Id, Message};
use serde_json::json;

use crate::agent::{Access, Class, Verdict, access, check};
use crate::{CmdError, Session};

/// Avery's IMAP account at Lumen, whose Inbox has `messages` from its server. Ana is a contact by
/// her own address, and a second contact has only her work address and no name, as the owner
/// once kept it.
fn session(messages: Vec<Message>) -> Session {
    let mut s = Session::empty();
    let a = s
        .run("account.add", &json!({"email": "avery@lumen.example", "displayName": "Avery Quinn", "incoming": {"host": "imap.lumen.example"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.run("people.new", &json!({"displayName": "Ana Example", "email": "ana@example.org"})).unwrap();
    s.run("people.new", &json!({"email": "ana.example@work.example"})).unwrap();
    let new = messages.into_iter().enumerate().map(|(i, m)| Message { uid: i as u32 + 1, ..m }).collect();
    let result = SyncResult {
        account: a,
        folders: vec![FolderDelta {
            id: None,
            remote: "INBOX".into(),
            kind: FolderKind::Inbox,
            uid_validity: 7,
            uid_seen: 50,
            new,
            ..Default::default()
        }],
        ..Default::default()
    };
    s.run("sync.apply", &json!({"result": result})).unwrap();
    s
}

fn mail(name: &str, email: &str, subject: &str) -> Message {
    Message {
        from: Address::new(name, email),
        subject: subject.into(),
        message_id: format!("{subject}@example.org"),
        date: 100,
        ..Default::default()
    }
}

fn id_of(s: &Session, subject: &str) -> Id {
    s.mailbox.messages.values().find(|m| m.subject == subject).map(|m| m.id).unwrap()
}

fn kinds(s: &mut Session, subject: &str) -> Vec<String> {
    let m = s.mailbox.messages.get(&id_of(s, subject)).unwrap().clone();
    s.sender_warnings(&m, true).iter().map(|w| w.kind().to_string()).collect()
}

/// The contact called `name`.
fn contact(s: &Session, name: &str) -> mailcraft_model::Contact {
    s.mailbox.contacts.values().find(|c| c.name() == name).map(|c| (**c).clone()).unwrap()
}

fn addresses(s: &Session, name: &str) -> Vec<String> {
    contact(s, name).emails.iter().map(|e| e.value.clone()).collect()
}

#[test]
fn its_them_adds_the_address_to_the_contact_and_later_mail_is_not_warned_of() {
    let mut s = session(vec![mail("Ana Example", "ana.example@work.example", "Monday"), mail("Ana Example", "Ana.Example@work.example", "Tuesday")]);
    // The contact that has the work address and no name doesn't stand for Ana's name.
    assert_eq!(kinds(&mut s, "Monday"), ["nameHidesAddress", "external"]);
    assert_eq!(kinds(&mut s, "Tuesday"), ["nameHidesAddress", "external"]);
    let ana = contact(&s, "Ana Example").id;
    let got = s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    assert_eq!(got, json!({"contact": ana, "address": "ana.example@work.example"}));
    assert_eq!(addresses(&s, "Ana Example"), ["ana@example.org", "ana.example@work.example"]);
    assert_eq!(contact(&s, "Ana Example").emails[1].label, "other");
    // The owner's own hand: the contact is theirs, trusted as their contacts are.
    assert!(!contact(&s, "Ana Example").by_agent);
    // Neither message is warned of now, whatever the case of its address.
    assert_eq!(kinds(&mut s, "Monday"), ["external"]);
    assert_eq!(kinds(&mut s, "Tuesday"), ["external"]);
    // Asked again, there is nothing to answer.
    assert!(s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Tuesday")})).is_err());
    // Undo takes the address away again, and the warning comes back; redo puts it back.
    assert!(s.undo());
    assert_eq!(addresses(&s, "Ana Example"), ["ana@example.org"]);
    assert_eq!(kinds(&mut s, "Tuesday"), ["nameHidesAddress", "external"]);
    assert!(s.redo());
    assert_eq!(kinds(&mut s, "Tuesday"), ["external"]);
}

#[test]
fn the_message_being_read_is_taken_when_none_is_named() {
    let mut s = session(vec![mail("Ana Example", "ana.example@work.example", "Monday")]);
    s.run("mail.select", &json!({"id": id_of(&s, "Monday")})).unwrap();
    s.run("people.addSenderAddress", &json!({})).unwrap();
    assert_eq!(addresses(&s, "Ana Example"), ["ana@example.org", "ana.example@work.example"]);
}

#[test]
fn never_beside_another_warning_nor_for_the_owners_own_name() {
    let mut failed = mail("Ana Example", "ana.example@work.example", "Failed");
    failed.headers = vec![("Authentication-Results".into(), "mx.lumen.example; dmarc=fail header.from=work.example".into())];
    let mut s = session(vec![
        failed,
        // One letter from Ana's own domain.
        mail("Ana Example", "ana@examp1e.org", "Lookalike"),
        mail("Avery Quinn", "avery.quinn@freemail.example", "Own"),
        mail("Ana Example", "ana@example.org", "Plain"),
        mail("Robin Hale", "robin@freemail.example", "Stranger"),
    ]);
    assert!(kinds(&mut s, "Failed").contains(&"failedCheck".to_string()), "{:?}", kinds(&mut s, "Failed"));
    assert!(kinds(&mut s, "Lookalike").contains(&"lookalikeSender".to_string()), "{:?}", kinds(&mut s, "Lookalike"));
    assert!(kinds(&mut s, "Own").contains(&"nameHidesAddress".to_string()));
    for subject in ["Failed", "Lookalike", "Own", "Plain", "Stranger"] {
        let before = s.mailbox.clone();
        let r = s.run("people.addSenderAddress", &json!({"id": id_of(&s, subject)}));
        assert!(matches!(r, Err(CmdError::Failed(_))), "{subject}: {r:?}");
        assert!(s.mailbox == before, "{subject} changed the mailbox");
    }
    assert_eq!(addresses(&s, "Ana Example"), ["ana@example.org"]);
}

#[test]
fn of_several_contacts_by_the_name_the_one_named_is_taken() {
    let mut s = session(vec![mail("Ana Example", "ana.example@work.example", "Monday")]);
    let first = contact(&s, "Ana Example").id;
    let second = s.run("people.new", &json!({"first": "Ana", "last": "Example", "email": "ana@home.example"})).unwrap()["id"].as_u64().unwrap();
    let nameless = s.mailbox.contacts.values().find(|c| c.has_email("ana.example@work.example")).map(|c| c.id).unwrap();
    let id = id_of(&s, "Monday");
    // Which one is the owner's to say.
    assert!(matches!(s.run("people.addSenderAddress", &json!({"id": id})), Err(CmdError::Params(_))));
    // Not a contact of another name, nor one that isn't there, nor a contact named wrongly.
    for wrong in [json!(nameless), json!(999_999), json!(null), json!("7"), json!(0)] {
        assert!(s.run("people.addSenderAddress", &json!({"id": id, "contact": wrong})).is_err(), "{wrong}");
    }
    s.run("people.addSenderAddress", &json!({"id": id, "contact": second})).unwrap();
    assert!(s.mailbox.contact(second).unwrap().has_email("ana.example@work.example"));
    assert!(!s.mailbox.contact(first).unwrap().has_email("ana.example@work.example"));
}

/// The address goes up to the server in the contact: one with a line break or another control
/// character in it, one that isn't an address, or one longer than an address can be is not taken
/// (as `people.edit` takes an address only on one line, and capped).
#[test]
fn an_address_a_contact_cant_be_given_is_refused() {
    let long = format!("{}@work.example", "a".repeat(250));
    let mut s = session(vec![
        mail("Ana Example", "ana\r\nbcc: x@work.example", "Broken"),
        mail("Ana Example", "an\u{0}a@work.example", "Nul"),
        mail("Ana Example", &long, "Long"),
        mail("Ana Example", "ana@@work.example", "Doubled"),
    ]);
    for subject in ["Broken", "Nul", "Long", "Doubled"] {
        // Warned of for Ana's name, as a usable address would be.
        assert!(kinds(&mut s, subject).contains(&"nameHidesAddress".to_string()), "{subject}: {:?}", kinds(&mut s, subject));
        let before = s.mailbox.clone();
        let r = s.run("people.addSenderAddress", &json!({"id": id_of(&s, subject)}));
        assert!(matches!(r, Err(CmdError::Failed(_))), "{subject}: {r:?}");
        assert!(s.mailbox == before, "{subject} changed the mailbox");
    }
    assert_eq!(addresses(&s, "Ana Example"), ["ana@example.org"]);
}

/// A message that is not in the mailbox (a message file opened without being filed) is not
/// offered "It's them": the command it would run can't be given it (#2959 review).
#[test]
fn a_message_not_in_the_mailbox_is_not_offered_its_them() {
    let mut s = session(vec![mail("Ana Example", "ana.example@work.example", "Monday")]);
    let stored = s.mailbox.messages.get(&id_of(&s, "Monday")).unwrap().clone();
    assert!(crate::cmd::sender_address::contact_for(&mut s, &stored, None).is_ok());
    // As a message file is read: no id, folder or server of the mailbox's.
    let unfiled = Message { id: 0, uid: 0, folder: 0, server: None, ..Message::clone(&stored) };
    assert!(s.mailbox.message(0).is_none());
    assert!(crate::cmd::sender_address::contact_for(&mut s, &unfiled, None).is_err());
}

/// Whose an address is decides whom MailCraft trusts: an agent may never say so, asked or not.
#[test]
fn an_agent_may_never_say_whose_an_address_is() {
    assert_eq!(access("people.addSenderAddress"), Some(Access::Never));
    let mut s = session(vec![mail("Ana Example", "ana.example@work.example", "Monday")]);
    let params = json!({"id": id_of(&s, "Monday")});
    let all = [Class::Send, Class::Delete, Class::Accounts, Class::Mailbox, Class::Settings, Class::Input];
    assert!(matches!(check(&s, "people.addSenderAddress", &params, &all), Verdict::Refuse(_)));
    // Run as an agent's all the same, it changes nothing.
    s.agent = Some(all.to_vec());
    let before = s.mailbox.clone();
    assert!(s.run("people.addSenderAddress", &params).is_err());
    assert!(s.mailbox == before);
    s.agent = None;
    assert_eq!(kinds(&mut s, "Monday"), ["nameHidesAddress", "external"]);
}

/// An agent's redo of the owner's "It's them", after the owner took it back, is the agent's
/// doing: the contact is marked as the agent's (#891), exactly as when an agent gives the contact
/// that address with `people.edit`. The known-name check counts a contact an agent marked as much
/// as any other, so the warning clears all the same: the redo does no more than that edit, which
/// an agent may make already. What the mark withholds is the rest of the owner's trust, such as
/// "Download pictures in mail from my contacts".
#[test]
fn an_agents_redo_of_its_them_leaves_the_contact_the_agents() {
    let mut s = session(vec![mail("Ana Example", "ana.example@work.example", "Monday")]);
    s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    assert!(!contact(&s, "Ana Example").by_agent);
    assert!(s.undo());
    // Putting back an address on a contact is what an agent may do anyway.
    assert_eq!(check(&s, "edit.redo", &json!({}), &[]), Verdict::Run);
    s.agent = Some(Vec::new());
    s.run("edit.redo", &json!({})).unwrap();
    s.agent = None;
    assert_eq!(addresses(&s, "Ana Example"), ["ana@example.org", "ana.example@work.example"]);
    assert!(contact(&s, "Ana Example").by_agent);
    // The same as the agent's own edit of the contact.
    let mut t = session(vec![mail("Ana Example", "ana.example@work.example", "Monday")]);
    let ana = contact(&t, "Ana Example").id;
    let edit = json!({"id": ana, "emails": [{"label": "work", "value": "ana@example.org"}, {"label": "other", "value": "ana.example@work.example"}]});
    assert_eq!(check(&t, "people.edit", &edit, &[]), Verdict::Run);
    t.agent = Some(Vec::new());
    t.run("people.edit", &edit).unwrap();
    t.agent = None;
    assert!(contact(&t, "Ana Example").by_agent);
    assert_eq!(kinds(&mut s, "Monday"), kinds(&mut t, "Monday"));
}
