// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! "It's them" (#2959): the owner's answer to a sender warning that a message carries the name
//! of someone they know on an address that isn't one of theirs. The address joins that
//! contact's, later mail from it is not warned of, and an undo takes it away again; never for
//! an agent, the owner's own name, or a message warned of for anything else.
//!
//! The people, hosts and addresses are invented.

use mailcraft_model::sync::{FolderDelta, SyncResult};
use mailcraft_model::{Address, FolderKind, Id, KnownAlias, Message};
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
    assert_eq!(got, json!({"contact": ana, "address": "ana.example@work.example", "kept": false}));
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

/// Not in Junk E-mail nor in a folder under it, where what a server or the owner took for junk is:
/// the message is moved out first, and then it is as before.
#[test]
fn not_in_junk_mail_until_the_message_is_moved_out() {
    let mut s = session(vec![mail("Ana Example", "ana.example@work.example", "Monday")]);
    let id = id_of(&s, "Monday");
    let inbox = s.mailbox.message(id).unwrap().folder;
    let junk = s.mailbox.folder_of_kind(s.mailbox.message(id).unwrap().account, FolderKind::Junk).unwrap();
    let under = s.run("folder.new", &json!({"name": "Sorted", "parent": junk})).unwrap()["id"].as_u64().unwrap();
    for folder in [junk, under] {
        s.run("mail.move", &json!({"id": id, "folder": folder})).unwrap();
        assert!(kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()), "still warned of");
        let m = s.mailbox.message(id).unwrap().clone();
        let why = "this message is in Junk E-mail: move it out of there first";
        assert_eq!(super::sender_address::contact_for(&mut s, &m, None).unwrap_err().to_string(), why, "what the window asks");
        assert_eq!(s.run("people.addSenderAddress", &json!({"id": id})).unwrap_err().to_string(), why);
        assert_eq!(addresses(&s, "Ana Example"), ["ana@example.org"]);
    }
    s.run("mail.move", &json!({"id": id, "folder": inbox})).unwrap();
    s.run("people.addSenderAddress", &json!({"id": id})).unwrap();
    assert!(!kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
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

// --- Where the address goes on a contact a server keeps (#2959 review: the owner's ruling) ---

use mailcraft_model::contact_sync::{ContactOutcome, ContactResult, ContactsUpload, ContactsUploaded, FolderOwner, RemoteContactFolder};
use mailcraft_model::remote::{ContactsDownload, RemoteContact};
use mailcraft_model::{AccountKind, Labeled};

const OWNER: &str = "avery@lumen.example";

/// Avery's account on an Exchange server, whose Inbox has `messages` and whose server keeps Ana
/// with `emails` (in a folder of Team's that may only be read, unless `writable`).
fn exchange(messages: Vec<Message>, emails: &[&str], writable: bool) -> (Session, Id) {
    let mut s = Session::empty();
    let a = s.run("account.add", &json!({"email": OWNER, "displayName": "Avery Quinn", "incoming": {"host": "imap.lumen.example"}})).unwrap()["id"]
        .as_u64()
        .unwrap();
    let new = messages.into_iter().enumerate().map(|(i, m)| Message { uid: i as u32 + 1, ..m }).collect();
    let folder = FolderDelta { id: None, remote: "INBOX".into(), kind: FolderKind::Inbox, uid_validity: 7, uid_seen: 50, new, ..Default::default() };
    s.run("sync.apply", &json!({"result": SyncResult { account: a, folders: vec![folder], ..Default::default() }})).unwrap();
    s.mailbox.account_mut(a).unwrap().kind = AccountKind::Exchange;
    assert!(s.mailbox.account(a).unwrap().contacts_in_ews());
    s.run("sync.applyContacts", &json!({"download": ana_there(a, emails, writable, 1)})).unwrap();
    (s, a)
}

/// Ana as the server has her, at version `version`.
fn ana_there(account: Id, emails: &[&str], writable: bool, version: u32) -> ContactsDownload {
    let labels = ["work", "home", "other"];
    let ana = RemoteContact {
        id: "c-ana".into(),
        change_key: format!("ck-ana-{version}"),
        first: "Ana".into(),
        last: "Example".into(),
        emails: emails.iter().enumerate().map(|(i, e)| Labeled::new(labels.get(i).copied().unwrap_or("other"), *e)).collect(),
        notes: format!("version {version}"),
        ..Default::default()
    };
    let folder = (!writable).then(|| RemoteContactFolder {
        id: "f-team".into(),
        name: "Team".into(),
        owner: FolderOwner::Mailbox("team@lumen.example".into()),
        writable: false,
        ..Default::default()
    });
    ContactsDownload { account, email: OWNER.into(), complete: true, folder, contacts: vec![ana], ..Default::default() }
}

fn upload(s: &mut Session, account: Id) -> ContactsUpload {
    serde_json::from_value(s.run("sync.contactChanges", &json!({"account": account})).unwrap()).unwrap()
}

fn answer(s: &mut Session, account: Id, upload: &ContactsUpload, result: ContactResult) {
    let outcomes = upload
        .ops
        .iter()
        .map(|op| ContactOutcome { op: op.clone(), result, remote: op.remote.clone(), change_key: "ck-ana-2".into(), ..Default::default() })
        .collect();
    let uploaded = ContactsUploaded { account, email: OWNER.into(), outcomes, ..Default::default() };
    s.run("sync.applyContactChanges", &json!({"result": uploaded})).unwrap();
}

/// What is kept beside Ana's contact, as (address, on its way to the server).
fn beside(s: &Session) -> Vec<(String, bool)> {
    let ana = contact(s, "Ana Example").id;
    s.mailbox.known_aliases.iter().filter(|a| a.contact == ana).map(|a| (a.address.clone(), a.sent)).collect()
}

const THREE: [&str; 3] = ["ana@example.org", "ana@home.example", "ana@old.example"];

/// An Exchange contact holds three addresses: a fourth is kept on this computer beside it, never
/// sent, and the next message from it isn't warned of; a read of the contact from its server
/// doesn't take it away, and undo does.
#[test]
fn a_fourth_address_of_an_exchange_contact_is_kept_here_and_answers_the_warning() {
    let (mut s, a) = exchange(
        vec![mail("Ana Example", "ana.example@work.example", "Monday"), mail("Ana Example", "ana.example@work.example", "Tuesday")],
        &THREE,
        true,
    );
    assert!(kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
    let got = s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    assert_eq!(got["kept"], true);
    // The contact is as the server has it, and nothing goes up.
    assert_eq!(addresses(&s, "Ana Example"), THREE);
    assert!(s.mailbox.contact_changes.is_empty());
    assert!(upload(&mut s, a).ops.is_empty());
    assert_eq!(beside(&s), [("ana.example@work.example".to_string(), false)]);
    assert!(!kinds(&mut s, "Tuesday").contains(&"nameHidesAddress".to_string()), "{:?}", kinds(&mut s, "Tuesday"));
    // A later read of the contact from its server, changed there, leaves it be.
    s.run("sync.applyContacts", &json!({"download": ana_there(a, &THREE, true, 2)})).unwrap();
    assert_eq!(contact(&s, "Ana Example").notes, "version 2");
    assert_eq!(beside(&s), [("ana.example@work.example".to_string(), false)]);
    assert!(!kinds(&mut s, "Tuesday").contains(&"nameHidesAddress".to_string()));
    // Undo takes it away again, and the warning is back; redo keeps it again.
    assert!(s.undo());
    assert!(beside(&s).is_empty());
    assert!(kinds(&mut s, "Tuesday").contains(&"nameHidesAddress".to_string()));
    assert_eq!(addresses(&s, "Ana Example"), THREE);
    assert!(s.redo());
    assert_eq!(beside(&s), [("ana.example@work.example".to_string(), false)]);
    assert!(!kinds(&mut s, "Tuesday").contains(&"nameHidesAddress".to_string()));
}

/// A contact of a folder that can only be read can't be changed: the address is kept beside it.
#[test]
fn a_contact_of_a_folder_that_can_only_be_read_keeps_it_here() {
    let (mut s, a) = exchange(vec![mail("Ana Example", "ana.example@work.example", "Monday")], &["ana@example.org"], false);
    assert!(crate::cmd::contacts_remote::read_only(&s.mailbox, &contact(&s, "Ana Example")));
    let got = s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    assert_eq!(got["kept"], true);
    assert_eq!(addresses(&s, "Ana Example"), ["ana@example.org"]);
    assert!(upload(&mut s, a).ops.is_empty());
    assert_eq!(beside(&s), [("ana.example@work.example".to_string(), false)]);
    assert!(!kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
    assert!(s.undo());
    assert!(beside(&s).is_empty());
    assert!(kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
}

/// With room on the server, the address joins the contact and goes up. Should the server refuse
/// that change, the address is not lost: it is kept beside the contact, and the warning stays
/// answered. Undo takes it away from there too.
#[test]
fn a_refused_change_keeps_the_address_here_and_the_warning_answered() {
    let (mut s, a) = exchange(vec![mail("Ana Example", "ana.example@work.example", "Monday")], &THREE[..2], true);
    let got = s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    assert_eq!(got["kept"], false);
    assert_eq!(addresses(&s, "Ana Example"), ["ana@example.org", "ana@home.example", "ana.example@work.example"]);
    let up = upload(&mut s, a);
    assert_eq!(up.ops.len(), 1);
    assert!(up.ops[0].values.emails.iter().any(|e| e.value == "ana.example@work.example"));
    // On its way: the contact has it, so it isn't counted twice.
    assert_eq!(beside(&s), [("ana.example@work.example".to_string(), true)]);
    answer(&mut s, a, &up, ContactResult::Refused);
    // As the server has it again, with the address kept beside it.
    assert_eq!(addresses(&s, "Ana Example"), THREE[..2]);
    assert!(s.mailbox.contact_changes.is_empty());
    assert_eq!(beside(&s), [("ana.example@work.example".to_string(), false)]);
    assert!(!kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()), "{:?}", kinds(&mut s, "Monday"));
    // A read of the contact after that doesn't take it away.
    s.run("sync.applyContacts", &json!({"download": ana_there(a, &THREE[..2], true, 2)})).unwrap();
    assert_eq!(beside(&s), [("ana.example@work.example".to_string(), false)]);
    assert!(s.undo());
    assert!(beside(&s).is_empty());
    assert_eq!(addresses(&s, "Ana Example"), THREE[..2]);
    assert!(kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
}

/// What is kept beside a contact is listed with it, and removed on the owner's word: the warning is
/// back, the contact and its server know nothing of it, and undo keeps it again.
#[test]
fn an_address_kept_beside_a_contact_is_seen_and_removed() {
    let (mut s, a) = exchange(vec![mail("Ana Example", "ana.example@work.example", "Monday")], &THREE, true);
    s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    let ana = contact(&s, "Ana Example").id;
    assert_eq!(s.run("people.get", &json!({"id": ana})).unwrap()["keptAddresses"], json!(["ana.example@work.example"]));
    // Only one that is kept there: not another, nor one of the contact itself.
    for other in ["bo@work.example", THREE[0]] {
        let before = s.mailbox.clone();
        let r = s.run("people.removeKeptAddress", &json!({"id": ana, "address": other}));
        assert_eq!(r.unwrap_err().to_string(), "that address isn't kept beside the contact");
        assert!(s.mailbox == before);
    }
    let params = json!({"id": ana, "address": " Ana.Example@work.example"});
    // The owner's alone, as It's them is.
    assert_eq!(access("people.removeKeptAddress"), Some(Access::Never));
    s.agent = Some(vec![Class::Settings]);
    assert!(s.run("people.removeKeptAddress", &params).is_err());
    s.agent = None;
    assert_eq!(s.run("people.removeKeptAddress", &params).unwrap(), json!({"contact": ana, "address": "ana.example@work.example"}));
    assert!(beside(&s).is_empty());
    assert!(s.run("people.get", &json!({"id": ana})).unwrap().get("keptAddresses").is_none());
    assert_eq!(addresses(&s, "Ana Example"), THREE);
    assert!(upload(&mut s, a).ops.is_empty());
    assert!(kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
    assert!(s.undo());
    assert_eq!(beside(&s), [("ana.example@work.example".to_string(), false)]);
    assert!(!kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
    assert!(s.redo());
    assert!(kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
}

/// One of a folder that can only be read is removed too: it is this computer's, not the folder's.
#[test]
fn an_address_kept_beside_a_contact_that_can_only_be_read_is_removed() {
    let (mut s, _) = exchange(vec![mail("Ana Example", "ana.example@work.example", "Monday")], &["ana@example.org"], false);
    s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    let ana = contact(&s, "Ana Example").id;
    s.run("people.removeKeptAddress", &json!({"id": ana, "address": "ana.example@work.example"})).unwrap();
    assert!(beside(&s).is_empty() && kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
}

/// An address the contact itself took is removed by editing the contact, before its server has it
/// or after, and the warning is back. A server that refuses the change then brings it back nowhere.
#[test]
fn an_address_the_contact_took_is_removed_by_editing_it() {
    for taken in [false, true] {
        let (mut s, a) = exchange(vec![mail("Ana Example", "ana.example@work.example", "Monday")], &THREE[..1], true);
        s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
        if taken {
            let up = upload(&mut s, a);
            answer(&mut s, a, &up, ContactResult::Done);
        }
        assert!(!kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()), "{taken}");
        let ana = contact(&s, "Ana Example").id;
        s.run("people.edit", &json!({"id": ana, "emails": [{"label": "work", "value": THREE[0]}]})).unwrap();
        assert!(kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()), "{taken}");
        if !taken {
            let up = upload(&mut s, a);
            answer(&mut s, a, &up, ContactResult::Refused);
            assert!(!beside(&s).iter().any(|(_, sent)| !sent), "removed is removed: {:?}", beside(&s));
            assert!(kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
        }
    }
}

/// Taken by the server, the address is the contact's, and no longer marked as on its way.
#[test]
fn a_change_the_server_takes_leaves_nothing_kept_here() {
    let (mut s, a) = exchange(vec![mail("Ana Example", "ana.example@work.example", "Monday")], &THREE[..1], true);
    s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    let up = upload(&mut s, a);
    answer(&mut s, a, &up, ContactResult::Done);
    assert!(s.mailbox.known_aliases.is_empty());
    assert_eq!(addresses(&s, "Ana Example"), ["ana@example.org", "ana.example@work.example"]);
    assert!(!kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
    // Undo takes it off the contact, and the server is told so.
    assert!(s.undo());
    assert_eq!(addresses(&s, "Ana Example"), ["ana@example.org"]);
    assert_eq!(s.mailbox.contact_changes.len(), 1);
    assert!(kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
}

/// So too when the answer was lost, or another device added it: the next read of the contact has it.
#[test]
fn a_contact_read_with_the_address_leaves_nothing_kept_here() {
    let (mut s, a) = exchange(vec![mail("Ana Example", "ana.example@work.example", "Monday")], &THREE[..1], true);
    s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    // A read of what the server had before: the address is still on its way.
    s.run("sync.applyContacts", &json!({"download": ana_there(a, &THREE[..1], true, 1)})).unwrap();
    assert_eq!(beside(&s), [("ana.example@work.example".to_string(), true)]);
    let mut there = ana_there(a, &[THREE[0], "ana.example@work.example"], true, 2);
    there.contacts[0].emails[1].label = "other".into();
    s.run("sync.applyContacts", &json!({"download": there})).unwrap();
    assert!(s.mailbox.contact_changes.is_empty(), "{:?}", s.mailbox.contact_changes);
    assert!(s.mailbox.known_aliases.is_empty(), "{:?}", s.mailbox.known_aliases);
    assert!(!kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
}

/// The most that is kept beside contacts holds back only what would be kept there: a contact on
/// this computer takes the address itself.
#[test]
fn a_contact_that_takes_the_address_itself_needs_no_room_beside_contacts() {
    let full = |s: &mut Session, contact: Id| {
        s.mailbox.known_aliases = (0..KnownAlias::MAX).map(|n| KnownAlias { contact, address: format!("a{n}@old.example"), sent: false }).collect();
    };
    let mut s = session(vec![mail("Ana Example", "ana@new.example", "Monday")]);
    let ana = contact(&s, "Ana Example").id;
    full(&mut s, ana);
    let said = s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    assert_eq!(said, json!({"contact": ana, "address": "ana@new.example", "kept": false}));
    assert_eq!(addresses(&s, "Ana Example"), ["ana@example.org", "ana@new.example"]);
    assert_eq!(s.mailbox.known_aliases.len(), KnownAlias::MAX);
    // One of a server's needs the room, whether it has a place for the address or not.
    for emails in [&THREE[..], &THREE[..1]] {
        let (mut s, _) = exchange(vec![mail("Ana Example", "ana.example@work.example", "Monday")], emails, true);
        let ana = contact(&s, "Ana Example").id;
        full(&mut s, ana);
        let refused = s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap_err();
        assert_eq!(refused.to_string(), "too many addresses are kept for your contacts on this computer");
    }
}

/// Deleting the contact takes what is kept beside it with it; undoing that brings both back.
#[test]
fn deleting_the_contact_drops_what_is_kept_beside_it() {
    let (mut s, _) = exchange(vec![mail("Ana Example", "ana.example@work.example", "Monday")], &THREE, true);
    s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    let ana = contact(&s, "Ana Example").id;
    s.run("people.delete", &json!({"id": ana})).unwrap();
    assert!(s.mailbox.known_aliases.is_empty());
    assert!(s.undo());
    assert_eq!(beside(&s), [("ana.example@work.example".to_string(), false)]);
}

/// Moved onto this computer (under a new id) or merged into another contact, the contact takes
/// what is kept beside it along.
#[test]
fn a_move_or_a_merge_of_the_contact_carries_what_is_kept_beside_it() {
    let (mut s, _) = exchange(vec![mail("Ana Example", "ana.example@work.example", "Monday")], &THREE, true);
    s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    let ana = contact(&s, "Ana Example").id;
    let moved = s.run("people.moveToFolder", &json!({"ids": [ana], "folder": 0})).unwrap()["moved"][0]["id"].as_u64().unwrap();
    assert_ne!(moved, ana);
    assert_eq!(s.mailbox.known_aliases.iter().map(|a| a.contact).collect::<Vec<_>>(), [moved]);
    assert!(!kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
    let other =
        s.run("people.new", &json!({"first": "Ana", "last": "Example", "email": "ana@home.example", "folder": 0})).unwrap()["id"].as_u64().unwrap();
    s.run("people.merge", &json!({"keep": other, "others": [moved]})).unwrap();
    assert_eq!(s.mailbox.known_aliases.iter().map(|a| a.contact).collect::<Vec<_>>(), [other]);
    assert!(!kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
    // Undone, it is beside the contact it was beside before the merge.
    assert!(s.undo());
    assert_eq!(s.mailbox.known_aliases.iter().map(|a| a.contact).collect::<Vec<_>>(), [moved]);
}

/// A mailbox file from before has none, and opens; one kept is kept across a save; what a file
/// says of them is checked as an address from a message is.
#[test]
fn what_is_kept_beside_contacts_is_in_the_mailbox_file() {
    let (mut s, _) = exchange(vec![mail("Ana Example", "ana.example@work.example", "Monday")], &THREE, true);
    let mut old = serde_json::to_value(&s.mailbox).unwrap();
    assert!(old.get("knownAliases").is_none());
    old.as_object_mut().unwrap().remove("knownAliases");
    let back: mailcraft_model::Mailbox = serde_json::from_value(old).unwrap();
    assert!(back.known_aliases.is_empty());
    s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    let ana = contact(&s, "Ana Example").id;
    let mut saved = serde_json::to_value(&s.mailbox).unwrap();
    let mut back: mailcraft_model::Mailbox = serde_json::from_value(saved.clone()).unwrap();
    back.repair();
    assert_eq!(back.known_aliases, s.mailbox.known_aliases);
    // A hostile file: another contact's that isn't there, an address that is none, one with a line
    // break, twice the same, and something that isn't one at all.
    saved["knownAliases"] = json!([
        {"contact": ana, "address": "ana.example@work.example"},
        {"contact": 999_999, "address": "x@work.example"},
        {"contact": ana, "address": "ana@@work.example"},
        {"contact": ana, "address": "ana\r\nbcc: x@work.example"},
        {"contact": ana, "address": "ANA.EXAMPLE@work.example"},
        "junk",
    ]);
    let mut back: mailcraft_model::Mailbox = serde_json::from_value(saved).unwrap();
    back.repair();
    assert_eq!(back.known_aliases.len(), 1);
    assert_eq!(back.known_aliases[0].address, "ana.example@work.example");
}

// --- Where the sender could be checked, and where not (#2959 review) ---

/// Mail from Ana's name at another address, taken in by Lumen's server, which put `results` above
/// its own hop (nothing, for `None`).
fn taken_in(subject: &str, results: Option<&str>) -> Message {
    let mut headers: Vec<(String, String)> = results.map(|r| ("Authentication-Results".to_string(), r.to_string())).into_iter().collect();
    headers.push(("Received".into(), "from mail.work.example by mx.lumen.example with ESMTPS; Wed, 14 Oct 2026 16:00:00 +0000".into()));
    Message { headers, hops_kept: true, ..mail("Ana Example", "ana.example@work.example", subject) }
}

const PASS: &str = "mx.lumen.example; dmarc=pass header.from=work.example";

/// `s`, its account made one of `kind` whose mail comes from `host` (an IMAP host, or none).
fn of_kind(mut s: Session, kind: AccountKind, host: Option<&str>) -> Session {
    let a = s.mailbox.accounts.iter().find(|a| a.email == OWNER).unwrap().id;
    let account = s.mailbox.account_mut(a).unwrap();
    account.kind = kind;
    account.incoming = host.map(|host| mailcraft_model::Server { host: host.into(), ..account.incoming.clone().unwrap() });
    s
}

/// What the known-name warning of the message says of whether its sender was checked.
fn checked(s: &mut Session, subject: &str) -> serde_json::Value {
    let id = id_of(s, subject);
    let got = s.run("mail.get", &json!({"id": id})).unwrap();
    got["warnings"].as_array().unwrap().iter().find(|w| w["kind"] == "nameHidesAddress").unwrap()["checked"].clone()
}

fn answered(s: &mut Session, subject: &str) -> Result<(), String> {
    let id = id_of(s, subject);
    s.run("people.addSenderAddress", &json!({"id": id})).map(|_| ()).map_err(|e| e.to_string())
}

const UNCHECKED: &str = "the sender of this message couldn't be checked";

/// Where the account's server gives a verdict, It's them takes a message with a pass and no other:
/// not one the server said nothing of, nor one it said something else of. That it gives them is
/// known from its other mail.
#[test]
fn its_them_needs_a_pass_where_the_server_gives_a_verdict() {
    let none = "mx.lumen.example; spf=none smtp.mailfrom=work.example; dmarc=none header.from=work.example";
    let mut s = session(vec![taken_in("Silent", None), taken_in("None", Some(none)), taken_in("Passed", Some(PASS))]);
    for subject in ["Silent", "None"] {
        assert_eq!(kinds(&mut s, subject), ["nameHidesAddress", "external"], "{subject}");
        assert_eq!(checked(&mut s, subject), json!(false), "{subject}");
        assert_eq!(answered(&mut s, subject), Err(UNCHECKED.to_string()), "{subject}");
    }
    assert_eq!(addresses(&s, "Ana Example"), ["ana@example.org"]);
    assert_eq!(checked(&mut s, "Passed"), json!(true));
    assert_eq!(answered(&mut s, "Passed"), Ok(()));
}

/// A verdict of the server's that comes with later mail is learnt then.
#[test]
fn a_server_is_known_to_give_verdicts_from_the_first_it_gives() {
    let mut s = session(vec![taken_in("Silent", None)]);
    assert_eq!(checked(&mut s, "Silent"), json!(false));
    let a = s.mailbox.accounts.iter().find(|a| a.email == OWNER).unwrap().id;
    let id = id_of(&s, "Silent");
    let folder = s.mailbox.message(id).unwrap().folder;
    let m = s.mailbox.message(id).unwrap().clone();
    assert!(super::sender_address::contact_for(&mut s, &m, None).is_ok());
    let other = Message { from: Address::new("Robin Hale", "robin@work.example"), uid: 9, ..taken_in("Robin", Some(PASS)) };
    s.run("sync.apply", &json!({"result": SyncResult {
        account: a,
        folders: vec![FolderDelta { id: Some(folder), remote: "INBOX".into(), kind: FolderKind::Inbox, uid_validity: 7, uid_seen: 60, new: vec![other], ..Default::default() }],
        ..Default::default()
    }}))
    .unwrap();
    assert!(super::sender_address::contact_for(&mut s, &m, None).is_err());
    // Another mailbox, whose account has the same number: nothing is known of its server.
    let another = session(vec![taken_in("Silent", None)]).mailbox;
    s.replace_mailbox(another, None);
    assert_eq!(answered(&mut s, "Silent"), Ok(()));
}

/// Microsoft 365, and a provider known to write its verdict on every message it takes in, give one
/// whatever the mailbox holds: a message without a pass isn't answered.
#[test]
fn its_them_needs_a_pass_at_microsoft_365_and_at_a_provider_that_always_judges() {
    let exchange = |results: &str| {
        let mut m = taken_in("Monday", None);
        m.headers = vec![
            ("Received".into(), "from DB9PR08MB0001.eurprd08.prod.outlook.com by AS8PR08MB0002.eurprd08.prod.outlook.com with HTTPS".into()),
            ("Authentication-Results".into(), results.into()),
            ("Received".into(), "from mail.work.example by DB5EUR03FT001.mail.protection.outlook.com with Microsoft SMTP Server".into()),
            ("X-MS-Exchange-Organization-MessageDirectionality".into(), "Incoming".into()),
        ];
        m
    };
    for (kind, host, message, passes) in [
        (AccountKind::Microsoft, None, exchange("spf=pass smtp.mailfrom=work.example; dmarc=pass action=none header.from=work.example"), true),
        (AccountKind::Microsoft, None, exchange("spf=none smtp.mailfrom=work.example; dmarc=none action=none header.from=work.example"), false),
        (AccountKind::Microsoft, None, taken_in("Monday", None), false),
        (AccountKind::Imap, Some("outlook.office365.com"), taken_in("Monday", None), false),
        (AccountKind::Imap, Some("imap.gmail.com"), taken_in("Monday", Some("mx.google.com; dmarc=pass header.from=work.example")), true),
        (AccountKind::Imap, Some("imap.gmail.com"), taken_in("Monday", None), false),
        (AccountKind::Imap, Some("imap.mail.me.com"), taken_in("Monday", None), false),
    ] {
        let mut s = of_kind(session(vec![message]), kind, host);
        assert_eq!(checked(&mut s, "Monday"), json!(passes), "{kind:?} {host:?}");
        assert_eq!(answered(&mut s, "Monday"), if passes { Ok(()) } else { Err(UNCHECKED.to_string()) }, "{kind:?} {host:?}");
    }
}

/// Where no pass could ever be shown, It's them stays, and the warning says that the sender wasn't
/// checked: an Exchange server's account, one of the other kinds whose server's word isn't read, an
/// IMAP server that writes no verdict (or none that is known for its own), and mail kept on this computer alone.
#[test]
fn its_them_stays_where_no_server_says_whether_the_sender_passed() {
    let foreign = "filter.elsewhere.example; dmarc=pass header.from=work.example";
    let below = {
        let mut m = taken_in("Monday", Some(PASS));
        m.headers.reverse();
        m
    };
    for (kind, host, message) in [
        (AccountKind::Exchange, None, taken_in("Monday", Some(PASS))),
        (AccountKind::Jmap, None, taken_in("Monday", Some(PASS))),
        (AccountKind::Zimbra, None, taken_in("Monday", Some(PASS))),
        (AccountKind::Local, None, taken_in("Monday", Some(PASS))),
        (AccountKind::Imap, Some("imap.lumen.example"), taken_in("Monday", None)),
        (AccountKind::Imap, Some("imap.lumen.example"), taken_in("Monday", Some(foreign))),
        // Written where a sender could have: nobody's word.
        (AccountKind::Imap, Some("imap.lumen.example"), below),
        // SPF alone vouches for nobody.
        (AccountKind::Imap, Some("imap.lumen.example"), taken_in("Monday", Some("mx.lumen.example; spf=pass smtp.mailfrom=work.example"))),
    ] {
        let said = format!("{kind:?} {:?}", message.headers.first());
        let mut s = of_kind(session(vec![message]), kind, host);
        assert_eq!(checked(&mut s, "Monday"), json!(false), "{said}");
        assert_eq!(answered(&mut s, "Monday"), Ok(()), "{said}");
    }
}

/// An agent's undo or redo never brings back an address kept beside a contact: whose an address is
/// stays the owner's word (#2959 review). The owner's own does.
#[test]
fn an_agents_undo_or_redo_brings_back_no_address_kept_beside_a_contact() {
    let (mut s, _) = exchange(vec![mail("Ana Example", "ana.example@work.example", "Monday")], &THREE, true);
    s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    let kept = [("ana.example@work.example".to_string(), false)];
    let agents = |s: &mut Session, command: &str| {
        s.agent = Some(vec![Class::Send, Class::Delete, Class::Accounts, Class::Mailbox, Class::Settings, Class::Input]);
        let r = s.run(command, &json!({}));
        s.agent = None;
        r.map_err(|e| e.to_string())
    };
    let refused = "only the owner says that an address is someone's, in the window";
    // Taking it away is let be; bringing it back isn't, and the step waits for the owner.
    agents(&mut s, "edit.undo").unwrap();
    assert!(beside(&s).is_empty());
    assert_eq!(agents(&mut s, "edit.redo").unwrap_err(), refused);
    assert!(beside(&s).is_empty());
    s.run("edit.redo", &json!({})).unwrap();
    assert_eq!(beside(&s), kept);
    // The same for an address the owner removed.
    let ana = contact(&s, "Ana Example").id;
    s.run("people.removeKeptAddress", &json!({"id": ana, "address": "ana.example@work.example"})).unwrap();
    assert_eq!(agents(&mut s, "edit.undo").unwrap_err(), refused);
    assert!(beside(&s).is_empty() && kinds(&mut s, "Monday").contains(&"nameHidesAddress".to_string()));
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(beside(&s), kept);
    // An agent's own change of something else is undone and done again as before.
    s.run("mail.flag", &json!({"id": id_of(&s, "Monday")})).unwrap();
    agents(&mut s, "edit.undo").unwrap();
    agents(&mut s, "edit.redo").unwrap();
    assert_eq!(beside(&s), kept);
}

/// Nor when the same address is kept beside somebody else: what was taken from this contact stays
/// taken. One that the step only moved to another contact goes back with it.
#[test]
fn an_agents_undo_gives_a_contact_no_address_that_is_only_another_ones() {
    let (mut s, _) = exchange(vec![mail("Ana Example", "ana.example@work.example", "Monday")], &THREE, true);
    s.run("people.addSenderAddress", &json!({"id": id_of(&s, "Monday")})).unwrap();
    let ana = contact(&s, "Ana Example").id;
    let bo = s.run("people.new", &json!({"displayName": "Bo Example", "email": "bo@example.org"})).unwrap()["id"].as_u64().unwrap();
    s.mailbox.known_aliases.push(KnownAlias { contact: bo, address: "Ana.Example@work.example".into(), sent: false });
    s.run("people.removeKeptAddress", &json!({"id": ana, "address": "ana.example@work.example"})).unwrap();
    s.agent = Some(vec![Class::Send, Class::Delete, Class::Accounts, Class::Mailbox, Class::Settings, Class::Input]);
    let refused = s.run("edit.undo", &json!({})).unwrap_err();
    assert_eq!(refused.to_string(), "only the owner says that an address is someone's, in the window");
    assert!(beside(&s).is_empty());
    s.agent = None;
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(beside(&s).len(), 1);
    // A move gives the contact a new id: its undo gives nobody an address they hadn't.
    let moved = s.run("people.moveToFolder", &json!({"ids": [ana], "folder": 0})).unwrap()["moved"][0]["id"].as_u64().unwrap();
    assert!(s.mailbox.kept_aliases(moved).count() == 1 && s.mailbox.kept_aliases(ana).count() == 0);
    s.agent = Some(vec![Class::Send, Class::Delete, Class::Accounts, Class::Mailbox, Class::Settings, Class::Input]);
    s.run("edit.undo", &json!({})).unwrap();
    assert_eq!(s.mailbox.kept_aliases(ana).count(), 1);
}
