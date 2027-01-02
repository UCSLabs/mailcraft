// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Contacts of Microsoft accounts merged into one (`super::super::contacts_merge`): the deletions
//! wait for the kept contact's change, across accounts too.

use super::*;

const CHANGE: ContactChangeKind = ContactChangeKind::Change;
const DELETE: ContactChangeKind = ContactChangeKind::Delete;

fn merge(r: &mut Rig, keep: &str, others: &[&str]) {
    let kept = r.called(keep);
    let others: Vec<Id> = others.iter().map(|o| r.called(o)).collect();
    run(&mut r.s, "people.merge", json!({"keep": kept, "others": others}));
}

/// The contacts as they read: without how often the owner changed their lists, which an undo or a
/// refusal counts on.
fn as_read(mailbox: &mailcraft_model::Mailbox) -> Vec<mailcraft_model::Contact> {
    mailbox.contacts.values().map(|c| mailcraft_model::Contact { list_edits: [0; 3], ..mailcraft_model::Contact::clone(c) }).collect()
}

#[test]
fn every_server_deletes_its_copy_only_once_the_kept_one_has_the_merge() {
    let mut r = Rig::new();
    merge(&mut r, "Bo", &["Cy", "Fay"]);
    assert!(r.due(r.eve).is_empty(), "another account's copy waits too");
    let ops = r.upload(r.ada).ops;
    assert_eq!(ops.iter().map(|o| (o.kind, o.remote.as_str())).collect::<Vec<_>>(), [(CHANGE, "c-bo")]);
    assert_eq!(ops[0].values.emails.len(), 3);
    // Not allowed the first time, and then failed: nothing goes yet.
    for result in [ContactResult::Denied, ContactResult::Failed] {
        r.answer(r.ada, &ops[0], result, "c-bo");
        assert!(r.due(r.eve).is_empty() && !r.due(r.ada).iter().any(|(k, _)| *k == DELETE), "{result:?}");
    }
    r.answer(r.ada, &ops[0], ContactResult::Done, "c-bo");
    assert_eq!(r.due(r.ada), [(DELETE, "c-cy".to_string())]);
    assert_eq!(r.due(r.eve), [(DELETE, "e-fay".to_string())]);
}

#[test]
fn a_refusal_brings_every_copy_back_where_it_was() {
    let mut r = Rig::new();
    let before = as_read(&r.s.mailbox);
    merge(&mut r, "Bo", &["Cy", "Fay"]);
    let ops = r.upload(r.ada).ops;
    let answer = r.answer(r.ada, &ops[0], ContactResult::Refused, "c-bo");
    assert_eq!(answer["messages"].as_array().map(Vec::len), Some(2), "{answer}");
    assert!(answer["messages"][1].as_str().unwrap().contains("back beside it"), "{answer}");
    assert_eq!(as_read(&r.s.mailbox), before);
    assert!(r.s.mailbox.contact_changes.is_empty());
}

#[test]
fn an_answer_to_an_earlier_change_lets_nothing_go() {
    let mut r = Rig::new();
    let bo = r.called("Bo");
    run(&mut r.s, "people.edit", json!({"id": bo, "title": "Analyst"}));
    let ops = r.upload(r.ada).ops;
    merge(&mut r, "Bo", &["Cy"]);
    r.answer(r.ada, &ops[0], ContactResult::Done, "c-bo");
    assert_eq!(r.due(r.ada), [(CHANGE, "c-bo".to_string())], "the merge itself hasn't gone");
    // And its refusal is no refusal of the merge.
    let mut r = Rig::new();
    let bo = r.called("Bo");
    run(&mut r.s, "people.edit", json!({"id": bo, "title": "Analyst"}));
    let ops = r.upload(r.ada).ops;
    merge(&mut r, "Bo", &["Cy"]);
    r.answer(r.ada, &ops[0], ContactResult::Refused, "c-bo");
    assert_eq!(r.due(r.ada).iter().filter(|(k, _)| *k == DELETE).count(), 0);
}

#[test]
fn addresses_merged_in_while_the_owners_own_were_on_their_way_still_go_up() {
    let mut r = Rig::new();
    let bo = r.called("Bo");
    run(&mut r.s, "people.edit", json!({"id": bo, "email": "bo.new@example.org"}));
    let ops = r.upload(r.ada).ops;
    merge(&mut r, "Bo", &["Cy"]);
    r.answer(r.ada, &ops[0], ContactResult::Done, "c-bo");
    assert_eq!(r.due(r.ada), [(CHANGE, "c-bo".to_string())], "the server hasn't Cy's address yet");
    assert!(r.upload(r.ada).ops[0].values.emails.len() > ops[0].values.emails.len());
}

#[test]
fn a_kept_contact_whose_account_goes_leaves_the_others_copies() {
    let mut r = Rig::new();
    let (fay, before) = (r.called("Fay"), r.s.mailbox.contacts.clone());
    merge(&mut r, "Bo", &["Cy", "Fay"]);
    run(&mut r.s, "account.remove", json!({"id": r.ada}));
    // (Ada's server never had the merge, so nothing else has what Fay's says.)
    assert_eq!(r.s.mailbox.contact(fay), before.get(&fay).map(|c| &**c));
    assert!(!r.s.mailbox.contacts.values().any(|c| c.first == "Cy" || c.first == "Bo"));
    assert!(r.due(r.eve).is_empty() && r.s.mailbox.contact_changes.is_empty());
    // One made here and not sent yet stays, with everything it has: the copies go.
    let mut r = Rig::new();
    let main = r.main(r.ada);
    run(&mut r.s, "people.new", json!({"first": "Gus", "folder": main}));
    merge(&mut r, "Gus", &["Fay"]);
    run(&mut r.s, "account.remove", json!({"id": r.ada}));
    let gus = r.s.mailbox.contact(r.called("Gus")).unwrap().clone();
    assert_eq!((gus.folder, gus.emails.len(), gus.merge_hold), (0, 1, None));
    assert_eq!(r.due(r.eve), [(DELETE, "e-fay".to_string())]);
}

#[test]
fn a_kept_contact_deleted_on_its_server_meanwhile_loses_nothing() {
    let mut r = Rig::new();
    merge(&mut r, "Bo", &["Cy"]);
    let gone = ContactsDownload { gone: vec!["c-bo".into()], ..delta(&r, 1, vec![]) };
    run(&mut r.s, "sync.applyContacts", json!({"download": gone}));
    // Made there again, and only then the copy goes.
    let ops = r.upload(r.ada).ops;
    assert_eq!(ops.iter().map(|o| o.kind).collect::<Vec<_>>(), [ContactChangeKind::Create]);
    assert_eq!(ops[0].values.emails.len(), 2);
    r.answer(r.ada, &ops[0], ContactResult::Done, "c-bo-2");
    assert_eq!(r.due(r.ada), [(DELETE, "c-cy".to_string())]);
}

#[test]
fn a_file_whose_waiting_changes_are_gone_brings_the_copies_back() {
    let mut r = Rig::new();
    let cy = r.called("Cy");
    merge(&mut r, "Bo", &["Cy"]);
    r.s.mailbox.contact_changes.retain(|n| n.kind == DELETE);
    r.s.mailbox.repair();
    assert!(r.due(r.ada).is_empty(), "held whatever became of the kept one's change");
    let read = delta(&r, 1, vec![]);
    run(&mut r.s, "sync.applyContacts", json!({"download": read}));
    assert!(r.s.mailbox.contact(cy).is_some());
    assert!(r.s.mailbox.contact_changes.is_empty());
}

#[test]
fn a_hostile_file_is_put_right() {
    let mut r = Rig::new();
    let bo = r.called("Bo");
    merge(&mut r, "Bo", &["Cy"]);
    let big = u64::MAX - 7;
    let hold = r.s.mailbox.contact_mut(bo).unwrap().merge_hold.as_deref_mut().unwrap();
    let old = hold.copies[0].id;
    hold.copies[0].id = big;
    let nested = hold.copies[0].clone();
    hold.copies[0].merge_hold = Some(Box::new(mailcraft_model::contact_sync::MergeHold { copies: vec![nested.clone()], ..Default::default() }));
    // (One that is here as well, and one nobody deleted.)
    hold.copies.push(mailcraft_model::Contact { id: bo, ..nested.clone() });
    hold.copies.push(mailcraft_model::Contact { id: u64::MAX, ..nested });
    r.s.mailbox.contact_changes.iter_mut().filter(|n| n.contact == old).for_each(|n| n.contact = big);
    r.s.mailbox.repair();
    let deleted = r.s.mailbox.contact_changes.iter().find(|n| n.kind == DELETE).unwrap().contact;
    let hold = r.s.mailbox.contact(bo).unwrap().merge_hold.as_deref().unwrap();
    assert_eq!(hold.copies.iter().map(|c| c.id).collect::<Vec<_>>(), [deleted, 0]);
    assert!(hold.copies.iter().all(|c| c.merge_hold.is_none()));
    assert_eq!(r.due(r.ada), [(CHANGE, "c-bo".to_string())]);
}

/// What such a server has of a contact and doesn't say (a photo) is not known here: no two are
/// taken for exact copies, and the window says so of one that goes.
#[test]
fn contacts_whose_server_may_have_more_are_no_exact_copies() {
    let mut r = Rig::new();
    let twins = vec![person("c-bo", "Bo"), person("c-bo2", "Bo"), person("c-cy", "Cy")];
    run(&mut r.s, "sync.applyContacts", json!({"download": download(r.ada, ADA, twins)}));
    let bos: Vec<Id> = r.s.mailbox.contacts.values().filter(|c| c.first == "Bo").map(|c| c.id).collect();
    assert_eq!(bos.len(), 2);
    assert_eq!(run(&mut r.s, "people.exactDuplicates", json!({})), json!({"people": 0, "copies": 0}));
    let merged = r.s.mailbox.contact(bos[0]).unwrap().clone();
    assert_eq!(crate::cmd::people_merge::may_lose(&r.s, &merged, &bos[1..]), bos[1..]);
}

/// A mailbox file from elsewhere says that a contact was merged into another and that nothing of it
/// waits: the contact is back, and isn't made on a server until the owner says so.
#[test]
fn a_contact_a_file_brings_back_from_a_merge_waits_for_the_owner() {
    // (One whose id in the file is out of range has none any more, and is given another.)
    for (held, numbered) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut r = Rig::new();
        let cy = r.called("Cy");
        merge(&mut r, "Bo", &["Cy"]);
        let bo = r.called("Bo");
        r.s.mailbox.contact_changes.clear();
        // (As no server had it: it would be made there.)
        let copy = &mut r.s.mailbox.contact_mut(bo).unwrap().merge_hold.as_mut().unwrap().copies[0];
        (copy.origin, copy.id) = (Default::default(), if numbered { cy } else { u64::MAX });
        r.s.mailbox.repair();
        if held {
            r.s.mailbox.hold_changes_from_file(true, mailcraft_model::CameFrom::Elsewhere);
        }
        crate::cmd::contacts_merge::settle(&mut r.s.mailbox);
        let back = r.called("Cy");
        assert!(r.s.mailbox.contact_changes.iter().any(|c| c.contact == back && c.kind == ContactChangeKind::Create));
        assert_eq!(crate::cmd::contacts_remote::contacts_due(&r.s.mailbox, r.ada, i64::MAX), !held);
        assert_eq!(r.s.mailbox.held_count(), usize::from(held), "the owner is asked about it");
    }
}

/// A mailbox an agent opens says that a contact was merged into another and that nothing of it waits:
/// the contact that comes back is nobody the owner is known to know, as every other one of that file.
#[test]
fn a_contact_back_from_a_merge_in_a_file_an_agent_opened_is_in_doubt() {
    let mut r = Rig::new();
    let address = r.s.mailbox.contact(r.called("Cy")).unwrap().emails[0].value.clone();
    merge(&mut r, "Bo", &["Cy"]);
    r.s.mailbox.contact_changes.clear();
    let data = mailcraft_charset::base64::STANDARD.encode(crate::io::write_mailbox(&r.s.mailbox).unwrap());
    for agent in [false, true] {
        let mut s = Session::empty();
        s.agent = agent.then(|| vec![crate::agent::Class::Mailbox]);
        run(&mut s, "file.open", json!({"name": "made.mailcraft", "data": data}));
        s.agent = None;
        crate::cmd::contacts_merge::settle(&mut s.mailbox);
        let back = s.mailbox.contacts.values().find(|c| c.first == "Cy").unwrap();
        let known = back.known_addresses().iter().any(|(known, _)| *known == address.to_lowercase());
        let doubted = back.doubted_addresses().iter().any(|(doubted, _)| *doubted == address.to_lowercase());
        assert_eq!((back.by_agent, known, doubted), (agent, !agent, agent));
    }
}
