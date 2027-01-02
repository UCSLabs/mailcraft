// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Contacts of a contacts server merged into one: the kept card's change goes first and the
//! copies' deletions only once the server has it, whatever is lost, undone or restarted in between.

use mailcraft_model::Contact;

use super::*;

/// The desk with these contacts besides Ada, each with an address of its own.
fn people(name: &str, more: &[&str]) -> Desk {
    let mut d = desk(name);
    for who in more {
        d.server.put(&format!("{BOOK}{who}.vcf"), &card(&format!("uid-{}", who.to_lowercase()), who));
    }
    d.server.merges = true;
    d.read();
    d
}

fn id_of(d: &Desk, name: &str) -> Id {
    d.s.mailbox.contacts.values().find(|c| c.name() == name).map(|c| c.id).unwrap_or_else(|| panic!("no {name}"))
}

fn merge(d: &mut Desk, keep: &str, others: &[&str]) -> Id {
    let kept = id_of(d, keep);
    let others: Vec<Id> = others.iter().map(|o| id_of(d, o)).collect();
    d.s.run("people.merge", &json!({"keep": kept, "others": others})).unwrap();
    kept
}

fn emails(c: &Contact) -> Vec<&str> {
    c.emails.iter().map(|e| e.value.as_str()).collect()
}

/// The contacts as they read: without how often the owner changed their lists, which an undo or a
/// refusal counts on.
fn as_read(mailbox: &mailcraft_model::Mailbox) -> Vec<mailcraft_model::Contact> {
    mailbox.contacts.values().map(|c| mailcraft_model::Contact { list_edits: [0; 3], ..mailcraft_model::Contact::clone(c) }).collect()
}

/// The program is closed and opened again: what the file says is all there is.
fn restart(d: &mut Desk) {
    let text = serde_json::to_string(&d.s.mailbox).unwrap();
    let mut read: mailcraft_model::Mailbox = serde_json::from_str(&text).unwrap();
    read.repair();
    assert_eq!((&read.contacts, &read.contact_changes), (&d.s.mailbox.contacts, &d.s.mailbox.contact_changes));
    d.s.mailbox = read;
    d.s.history.clear();
    d.s.dav_contacts = Default::default();
}

const CHANGE: DavWriteKind = DavWriteKind::Change;
const DELETE: DavWriteKind = DavWriteKind::Delete;

#[test]
fn a_merge_changes_the_kept_card_first_and_deletes_the_copies_then() {
    let mut d = people("merge", &["Ben", "Eve"]);
    let kept = merge(&mut d, "Ada", &["Ben", "Eve"]);
    assert_eq!(emails(d.s.mailbox.contact(kept).unwrap()), ["uid-ada@example.org", "uid-ben@example.org", "uid-eve@example.org"]);
    assert_eq!(d.s.mailbox.contacts.len(), 1);
    restart(&mut d);
    assert_eq!(d.send(Wire::Fine), [CHANGE]);
    assert!(d.s.mailbox.contact(kept).unwrap().merge_hold.is_none(), "nothing waits for it any more");
    restart(&mut d);
    assert_eq!(d.send(Wire::Fine), [DELETE, DELETE]);
    let raw = d.server.one();
    assert!(["uid-ada@", "uid-ben@", "uid-eve@"].iter().all(|m| raw.contains(m)) && raw.contains("PHOTO"), "{raw}");
    d.settle();
}

#[test]
fn no_copy_is_deleted_while_it_is_not_known_that_the_kept_card_arrived() {
    for wire in [Wire::LostAnswer, Wire::Unread, Wire::LostWrite, Wire::Down] {
        let mut d = people("merge-lost", &["Ben"]);
        merge(&mut d, "Ada", &["Ben"]);
        assert_eq!(d.send(wire), [CHANGE], "{wire:?}");
        restart(&mut d);
        // (Nor while the server can't be reached.)
        assert!(!d.send(Wire::Down).contains(&DELETE), "{wire:?}");
        assert_eq!(d.server.cards.len(), 2);
        d.settle();
        assert!(d.server.one().contains("uid-ben@") && d.server.one().contains("uid-ada@"), "{wire:?}");
    }
}

#[test]
fn a_refused_merge_brings_the_copies_back_and_says_so() {
    let mut d = people("merge-refused", &["Ben"]);
    let before = d.s.mailbox.contacts.clone();
    // (What the owner changed of the copy and hasn't gone up yet comes back too, and goes.)
    let ben = id_of(&d, "Ben");
    d.s.run("people.edit", &json!({"id": ben, "nickname": "Benny"})).unwrap();
    merge(&mut d, "Ada", &["Ben"]);
    restart(&mut d);
    assert_eq!(d.send(Wire::Refuses(507)), [CHANGE]);
    assert_eq!(d.server.cards.len(), 2);
    assert_eq!(emails(&d.s.mailbox.contacts[&d.ada()]), emails(&before[&d.ada()]));
    assert_eq!(d.s.mailbox.contact(ben).unwrap().nickname, "Benny");
    assert_eq!(d.said.len(), 2, "{:?}", d.said);
    let back = "What was merged into \"Ada\" is back beside it. Your version of \"Ada\" is kept as a contact on this computer.";
    assert!(d.said[0].contains("no room for it") && d.said[1] == back, "{:?}", d.said);
    // The version the server refused is a contact of its own, which waits for nothing.
    let own = d.s.mailbox.contacts.values().find(|c| c.folder == 0).unwrap();
    assert!(own.name() == "Ada" && own.emails.len() == 2 && own.merge_hold.is_none(), "{own:?}");
    assert_eq!(d.send(Wire::Fine), [CHANGE]);
    d.settle();
    assert_eq!(d.count("Ben"), (1, 1));
}

#[test]
fn a_copy_of_this_computer_is_back_when_the_server_refuses_the_kept_one() {
    let mut d = people("merge-local", &[]);
    let local = d.s.run("people.new", &json!({"displayName": "Cleo", "email": "cleo@example.org", "folder": 0})).unwrap()["id"].as_u64().unwrap();
    let was = d.s.mailbox.contact(local).cloned();
    merge(&mut d, "Ada", &["Cleo"]);
    assert!(d.s.mailbox.contact(local).is_none());
    restart(&mut d);
    d.send(Wire::Refuses(403));
    assert_eq!(d.s.mailbox.contact(local).cloned(), was);
    d.settle();
}

#[test]
fn a_kept_contact_of_this_computer_waits_for_no_server() {
    let mut d = people("merge-here", &["Ben"]);
    let kept = d.s.run("people.new", &json!({"displayName": "Cleo", "folder": 0})).unwrap()["id"].as_u64().unwrap();
    merge(&mut d, "Cleo", &["Ada", "Ben"]);
    assert_eq!(emails(d.s.mailbox.contact(kept).unwrap()).len(), 2);
    assert_eq!(d.send(Wire::Fine), [DELETE, DELETE]);
    assert!(d.server.cards.is_empty());
}

#[test]
fn a_new_kept_contact_is_made_before_the_copies_go() {
    let mut d = people("merge-new", &["Ben"]);
    d.make();
    merge(&mut d, "Cleo", &["Ada", "Ben"]);
    assert_eq!(d.send(Wire::Down), [DavWriteKind::Create]);
    restart(&mut d);
    assert_eq!(d.send(Wire::Fine), [DavWriteKind::Create]);
    assert_eq!(d.send(Wire::Fine), [DELETE, DELETE]);
    d.settle();
    // Refused, it is kept on this computer and the copies are back.
    let mut d = people("merge-new-refused", &["Ben"]);
    let kept = d.make();
    merge(&mut d, "Cleo", &["Ada", "Ben"]);
    assert_eq!(d.send(Wire::Refuses(403)), [DavWriteKind::Create]);
    assert_eq!((d.s.mailbox.contact(kept).unwrap().folder, d.s.mailbox.contacts.len(), d.server.cards.len()), (0, 3, 2));
    assert!(d.s.mailbox.contact_changes.is_empty());
}

/// The kept contact is new, the answer to its making is lost, and somebody changes there what the
/// merge then changes here: the server's stands, so what was merged into it stays as it was.
#[test]
fn a_new_kept_contact_changed_there_before_its_answer_was_known_brings_the_copies_back() {
    let mut d = people("merge-new-changed", &["Ben"]);
    let kept = d.make();
    assert_eq!(d.send(Wire::LostAnswer), [DavWriteKind::Create]);
    merge(&mut d, "Cleo", &["Ben"]);
    let (href, raw) = d.server.cards.iter().find(|(_, (_, raw))| raw.contains("FN:Cleo")).map(|(h, (_, raw))| (h.clone(), raw.clone())).unwrap();
    d.server.put(&href, &raw.replace("END:VCARD", "EMAIL:cleo@example.org\r\nEND:VCARD"));
    d.settle();
    assert_eq!(emails(d.s.mailbox.contact(kept).unwrap()), ["cleo@example.org"]);
    assert_eq!(d.count("Ben"), (1, 1));
}

/// Merged, undone, the kept contact deleted on the server, and done again: there is nothing to merge
/// into any more, so the copy stays, here and there.
#[test]
fn a_merge_done_again_into_a_contact_deleted_meanwhile_leaves_the_copy() {
    let mut d = people("merge-redo-gone", &["Ben"]);
    merge(&mut d, "Ada", &["Ben"]);
    d.undo();
    d.server.cards.retain(|_, (_, raw)| raw.contains("uid-ben@"));
    d.read_all();
    assert_eq!((d.count("Ada"), d.count("Ben")), ((0, 0), (1, 1)));
    d.s.run("edit.redo", &json!({})).unwrap();
    assert!(d.s.mailbox.contact_changes.is_empty(), "{:?}", d.s.mailbox.contact_changes);
    d.settle();
    assert_eq!((d.count("Ada"), d.count("Ben")), ((0, 0), (1, 1)));
}

/// The same with exact copies, where the merge leaves the kept contact as it was.
#[test]
fn exact_copies_merged_again_after_the_kept_one_was_deleted_leave_the_last() {
    let mut d = people("merge-redo-exact", &[]);
    copy(&mut d, "Ada", 1, "");
    d.read();
    assert_eq!(exact(&mut d), (1, 1));
    d.s.run("people.mergeExact", &json!({})).unwrap();
    let [kept] = d.s.mailbox.contacts.values().map(|c| c.origin.id.clone()).collect::<Vec<_>>().try_into().unwrap();
    d.undo();
    d.server.cards.remove(&kept);
    d.read_all();
    assert_eq!(d.count("Ada"), (1, 1));
    d.s.run("edit.redo", &json!({})).unwrap();
    assert!(d.s.mailbox.contact_changes.is_empty(), "{:?}", d.s.mailbox.contact_changes);
    d.settle();
    assert_eq!(d.count("Ada"), (1, 1));
}

/// Merged, undone, the copy changed on the server, and done again: the kept contact never had what
/// is new there, so the copy stays with it, also when the kept one's change is refused, and when the
/// merge is undone once more.
#[test]
fn a_merge_done_again_leaves_a_copy_changed_meanwhile() {
    for refused in [false, true] {
        let mut d = people(&format!("merge-redo-changed-{refused}"), &["Ben"]);
        merge(&mut d, "Ada", &["Ben"]);
        d.undo();
        d.server.put(&format!("{BOOK}Ben.vcf"), &card("uid-ben", "Ben").replace("END:VCARD", "TEL:+1 555 0100\r\nEND:VCARD"));
        d.read();
        let phones = |d: &Desk| d.s.mailbox.contact(id_of(d, "Ben")).unwrap().phones.len();
        let had = phones(&d);
        assert!(had > 0);
        d.s.run("edit.redo", &json!({})).unwrap();
        assert_eq!((d.count("Ben"), phones(&d)), ((1, 1), had));
        if refused {
            d.send(Wire::Refuses(403));
        }
        d.settle_all();
        assert_eq!((d.count("Ben"), phones(&d)), ((1, 1), had), "{refused}");
        d.undo();
        d.settle_all();
        assert_eq!((d.count("Ben"), phones(&d)), ((1, 1), had), "{refused}");
        assert!(d.server.cards.values().any(|(_, raw)| raw.contains("555 0100")), "{refused}");
    }
}

#[test]
fn undo_and_redo_keep_the_deletions_waiting() {
    let mut d = people("merge-undo", &["Ben"]);
    let before = as_read(&d.s.mailbox);
    let kept = merge(&mut d, "Ada", &["Ben"]);
    d.undo();
    assert_eq!(as_read(&d.s.mailbox), before);
    assert!(d.s.mailbox.contact_changes.is_empty());
    d.s.run("edit.redo", &json!({})).unwrap();
    assert_eq!(d.send(Wire::Down), [CHANGE], "done again, it waits again");
    // Another step undone meanwhile lets nothing go.
    d.s.run("people.edit", &json!({"id": kept, "title": "Analyst"})).unwrap();
    d.undo();
    assert_eq!(d.send(Wire::Down), [CHANGE]);
    assert_eq!(d.send(Wire::Fine), [CHANGE]);
    // Undone between the two: the copy never went, and the card is as it was.
    d.undo();
    assert_eq!(d.s.mailbox.contacts.len(), 2);
    d.settle();
    assert_eq!((d.count("Ben"), d.server.cards.len()), ((1, 1), 2));
    // Done again once the server had all of it, and undone after that: the copy is made again.
    d.s.run("edit.redo", &json!({})).unwrap();
    d.settle();
    assert!(d.server.one().contains("uid-ben@"));
    d.undo();
    d.settle();
    assert_eq!((d.count("Ben"), d.count("Ada")), ((1, 1), (1, 1)));
}

#[test]
fn an_edit_undone_after_the_merge_went_through_waits_for_nothing() {
    let mut d = people("merge-late", &["Ben"]);
    let kept = merge(&mut d, "Ada", &["Ben"]);
    // (While the merge waits.)
    d.s.run("people.edit", &json!({"id": kept, "title": "Analyst"})).unwrap();
    d.settle();
    d.undo();
    assert!(d.s.mailbox.contact(kept).unwrap().merge_hold.is_none(), "what was deleted there long ago isn't held");
    d.send(Wire::Refuses(403));
    assert_eq!(d.count("Ben"), (0, 0), "nor back");
    d.settle();
}

/// Somebody deletes the kept contact on the server before the merge got there: what was merged into
/// it is back, here and there, and the owner's version of the kept one stays on this computer.
#[test]
fn a_kept_contact_deleted_on_the_server_brings_the_copies_back() {
    let mut d = people("merge-gone", &["Ben"]);
    merge(&mut d, "Ada", &["Ben"]);
    d.server.cards.retain(|_, (_, raw)| raw.contains("uid-ben@"));
    d.read_all();
    d.settle();
    assert_eq!((d.count("Ada"), d.count("Ben")), ((1, 0), (1, 1)));
    let own = d.s.mailbox.contacts.values().find(|c| c.folder == 0).unwrap();
    assert!(own.emails.len() == 2 && own.merge_hold.is_none(), "{own:?}");
}

#[test]
fn a_kept_contact_merged_into_another_takes_what_waits_for_it_along() {
    let mut d = people("merge-chain", &["Ben", "Eve"]);
    merge(&mut d, "Ada", &["Ben"]);
    let kept = merge(&mut d, "Eve", &["Ada"]);
    assert_eq!(emails(d.s.mailbox.contact(kept).unwrap()).len(), 3);
    restart(&mut d);
    assert_eq!(d.send(Wire::Refuses(403)), [CHANGE]);
    // (And the owner's version of it, on this computer.)
    assert_eq!((d.s.mailbox.contacts.len(), d.server.cards.len()), (4, 3));
    merge(&mut d, "Eve", &["Ada", "Ben"]);
    d.settle();
    assert!(["uid-ada@", "uid-ben@", "uid-eve@"].iter().all(|m| d.server.one().contains(m)));
}

#[test]
fn a_merge_is_refused_for_an_address_book_that_can_only_be_read() {
    let mut d = people("merge-read-only", &["Ben"]);
    let book = DavCalendar { href: BOOK.into(), name: "People".into(), read_only: true, ..Default::default() };
    d.take_in(DavDownload { listing: Some(DavListing { calendars: vec![book], complete: true, capped: false }), ..Default::default() });
    let (ada, ben) = (id_of(&d, "Ada"), id_of(&d, "Ben"));
    let local = d.s.run("people.new", &json!({"displayName": "Cleo", "folder": 0})).unwrap()["id"].as_u64().unwrap();
    for (keep, other) in [(ada, ben), (local, ben), (ada, local)] {
        let said = d.s.run("people.merge", &json!({"keep": keep, "others": [other]})).unwrap_err().to_string();
        assert!(said.contains("can only be read") && said.contains("People"), "{said}");
    }
    let g = d.s.run("people.findDuplicates", &json!({"ids": [ada, ben]})).unwrap()["groups"][0].clone();
    assert!(g["mergeable"] == json!(false) && g["locked"][0]["why"].as_str().unwrap().contains("only be read"), "{g}");
    assert!(d.s.mailbox.contact_changes.is_empty());
}

/// A copy of the card of `who` under another address and UID, with `more` besides.
fn copy(d: &mut Desk, who: &str, n: usize, more: &str) {
    let raw = card(&format!("uid-{}", who.to_lowercase()), who).replace("UID:uid-", &format!("UID:copy{n}-"));
    d.server.put(&format!("{BOOK}{who}-{n}.vcf"), &raw.replace("END:VCARD", &format!("{more}END:VCARD")));
}

fn exact(d: &mut Desk) -> (u64, u64) {
    let v = d.s.run("people.exactDuplicates", &json!({})).unwrap();
    (v["people"].as_u64().unwrap(), v["copies"].as_u64().unwrap())
}

#[test]
fn exact_copies_go_at_once_and_a_card_that_says_more_is_none() {
    let mut d = people("exact", &["Ben"]);
    copy(&mut d, "Ada", 1, "");
    copy(&mut d, "Ada", 2, "");
    // The same in all that is shown, but not on their cards.
    copy(&mut d, "Ada", 3, "X-SPOUSE:Gil\r\n");
    copy(&mut d, "Ben", 1, "");
    d.read();
    assert_eq!(d.s.mailbox.contacts.len(), 6);
    assert_eq!(exact(&mut d), (2, 3));
    // One whose card isn't kept as its server has it can't be told to be one.
    crate::dav_cards::Cards::open(d.s.path.as_deref().unwrap(), d.id).drop_one(&format!("{BOOK}Ada-2.vcf"));
    assert_eq!(exact(&mut d), (2, 2));
    d.server.put(&format!("{BOOK}Ada-2.vcf"), &d.server.cards[&format!("{BOOK}Ada-1.vcf")].1.clone());
    d.read();
    // The favourite stays, whatever its age; nothing of any card changes.
    let second = d.s.mailbox.contacts.values().find(|c| c.origin.id.ends_with("Ada-2.vcf")).unwrap().id;
    d.s.run("people.favorite", &json!({"id": second, "value": true})).unwrap();
    let cards = d.server.cards.clone();
    let before = d.s.mailbox.contacts.clone();
    assert_eq!(d.s.run("people.mergeExact", &json!({})).unwrap(), json!({"people": 2, "copies": 3}));
    assert!(d.s.mailbox.contact(second).is_some_and(|c| c.favorite && c.merge_hold.is_none()));
    assert_eq!(exact(&mut d), (0, 0));
    d.undo();
    assert_eq!(d.s.mailbox.contacts, before);
    d.s.run("edit.redo", &json!({})).unwrap();
    assert_eq!(d.send(Wire::Fine), [DELETE, DELETE, DELETE]);
    d.settle();
    assert_eq!(d.server.cards.len(), 3);
    assert!(d.server.cards.iter().all(|(href, card)| cards[href] == *card));
    assert!(d.s.run("people.mergeExact", &json!({})).unwrap_err().to_string().contains("no contact has an exact copy"));
}

#[test]
fn what_would_go_with_a_copy_and_is_not_shown_is_known_before_the_merge() {
    let mut d = people("merge-unshown", &["Ben"]);
    let plain = |who: &str| format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:uid-{who}\r\nFN:{who}\r\nN:;{who};;;\r\nEND:VCARD\r\n");
    for who in ["Plain", "Lost"] {
        d.server.put(&format!("{BOOK}{who}.vcf"), &plain(who));
    }
    d.read();
    crate::dav_cards::Cards::open(d.s.path.as_deref().unwrap(), d.id).drop_one(&format!("{BOOK}Lost.vcf"));
    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[1; 40]].concat();
    let picture = |byte: u8| mailcraft_model::ContactPicture::new([png.as_slice(), &[byte]].concat());
    let own =
        |d: &mut Desk, first: &str, byte: u8| d.s.mailbox.add_contact(Contact { first: first.into(), picture: picture(byte), ..Default::default() });
    assert!(picture(1).is_some());
    let (same, other) = (own(&mut d, "Same", 1), own(&mut d, "Other", 2));
    let [ada, ben, plain, lost] = ["Ada", "Ben", "Plain", "Lost"].map(|who| id_of(&d, who));
    let merged = Contact { picture: picture(1), ..d.s.mailbox.contact(ada).unwrap().clone() };
    // Ben's card has what isn't shown, Lost's can't be looked at, and Other's picture is another.
    let may_lose = crate::cmd::people_merge::may_lose(&d.s, &merged, &[ben, plain, lost, same, other]);
    assert_eq!(may_lose, [ben, lost, other]);
}

#[test]
fn an_exact_copy_waits_for_what_its_kept_one_has_still_to_say() {
    let mut d = people("exact-waiting", &[]);
    copy(&mut d, "Ada", 1, "");
    d.read();
    // Both edited alike, and only the copy's edit is through.
    let ids: Vec<Id> = d.s.mailbox.contacts.keys().copied().collect();
    d.s.run("people.edit", &json!({"id": ids[1], "title": "Analyst"})).unwrap();
    d.send(Wire::Fine);
    d.s.run("people.edit", &json!({"id": ids[0], "title": "Analyst"})).unwrap();
    assert_eq!(exact(&mut d), (1, 1));
    d.s.run("people.mergeExact", &json!({})).unwrap();
    assert_eq!(d.send(Wire::Down), [CHANGE]);
    assert_eq!(d.send(Wire::Fine), [CHANGE]);
    assert_eq!(d.send(Wire::Fine), [DELETE]);
    assert!(d.server.one().contains("TITLE:Analyst"));
}

/// Merges, edits, undos, restarts and every way a request can end, in any order: no address of
/// anybody's is ever nowhere here, and no card is deleted while it alone has one.
#[test]
fn whatever_happens_to_a_merge_no_address_is_lost() {
    let wires = [Wire::Fine, Wire::Fine, Wire::LostAnswer, Wire::Unread, Wire::LostWrite, Wire::Down, Wire::Refuses(403)];
    let marks = ["uid-ada@", "uid-ben@", "uid-eve@", "uid-gil@", "uid-dot@"];
    let (mut held, mut back) = (0, 0);
    for round in 1..=20u32 {
        let mut seed = round * 13;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (seed >> 16) % n
        };
        let mut d = people("merge-any", &["Ben", "Eve", "Gil", "Dot"]);
        d.server.moved_out = ["Ada", "Ben", "Eve", "Gil", "Dot"].map(str::to_string).into();
        for step in 0..120 {
            let at = format!("round {round}, step {step}");
            let ids: Vec<Id> = d.s.mailbox.contacts.keys().copied().collect();
            let pick = |n: u32| ids[n as usize % ids.len()];
            match next(12) {
                0 | 1 => {
                    let (keep, other) = (pick(next(1_000)), pick(next(1_000)));
                    if keep != other {
                        let _ = d.s.run("people.merge", &json!({"keep": keep, "others": [other]}));
                    }
                }
                2 => drop(d.s.run("people.edit", &json!({"id": pick(next(1_000)), "title": format!("v{step}")}))),
                3 | 4 => drop(d.s.run("edit.undo", &json!({}))),
                5 => drop(d.s.run("edit.redo", &json!({}))),
                6 => restart(&mut d),
                7 => [Desk::read, Desk::read_all][next(2) as usize](&mut d),
                _ => {
                    let (cards, notes) = (d.server.cards.clone(), d.s.mailbox.contact_changes.len());
                    held += usize::from(!super::super::contacts_move::held_deletions(&d.s.mailbox).is_empty());
                    let sent = d.send(wires[next(7) as usize]);
                    assert!(sent.len() <= notes, "{at}");
                    let here: Vec<&str> = d.s.mailbox.contacts.values().filter(|c| c.folder == 0).flat_map(|c| emails(c)).collect();
                    for (_, raw) in cards.iter().filter(|(href, _)| !d.server.cards.contains_key(*href)).map(|(_, card)| card) {
                        for mark in marks.iter().filter(|m| raw.contains(*m)) {
                            let there = d.server.cards.values().any(|(_, raw)| raw.contains(mark)) || here.iter().any(|e| e.contains(mark));
                            assert!(there, "{at}: {mark} went from the server");
                        }
                    }
                }
            }
            back += usize::from(d.said.iter().any(|l| l.contains("is back beside it")));
            d.said.clear();
            d.sound();
            for mark in marks {
                assert!(d.s.mailbox.contacts.values().flat_map(|c| emails(c)).any(|e| e.contains(mark)), "{at}: {mark} is nowhere here");
            }
        }
        for _ in 0..8 {
            d.send(Wire::Fine);
        }
        d.read();
        d.settle();
        for mark in marks {
            let there = d.server.cards.values().any(|(_, raw)| raw.contains(mark));
            assert!(
                there || d.s.mailbox.contacts.values().filter(|c| c.folder == 0).flat_map(|c| emails(c)).any(|e| e.contains(mark)),
                "{round}: {mark}"
            );
        }
    }
    assert!(held > 20 && back > 5, "{held} {back}: what this is about happened");
}

/// 5,000 contacts of an address book, 336 people of them with 588 exact copies.
#[test]
fn a_large_address_book_is_counted_and_merged_in_no_time() {
    let mut d = people("exact-large", &[]);
    for i in 0..4_411usize {
        let who = format!("P{i}");
        d.server.put(&format!("{BOOK}{who}.vcf"), &card(&format!("uid-{who}"), &who));
        for n in 0..(usize::from(i < 336) + usize::from(i < 252)) {
            let raw = card(&format!("uid-{who}"), &who).replace("UID:uid-", &format!("UID:copy{n}-"));
            d.server.put(&format!("{BOOK}{who}-{n}.vcf"), &raw);
        }
    }
    d.read_all();
    for _ in 0..40 {
        if d.s.mailbox.contacts.len() < 5_000 {
            d.read_all();
        }
    }
    assert_eq!(d.s.mailbox.contacts.len(), 5_000);
    let at = std::time::Instant::now();
    assert_eq!(exact(&mut d), (336, 588));
    let counted = at.elapsed();
    let at = std::time::Instant::now();
    d.s.run("people.mergeExact", &json!({})).unwrap();
    let merged = at.elapsed();
    let at = std::time::Instant::now();
    d.undo();
    let at_once = std::time::Instant::now();
    let search = &mut crate::cmd::people_exact::Search::default();
    search.start(&d.s);
    println!("one pass over them without a card: {:?}", at_once.elapsed());
    let (mut rounds, mut reads) = (1, 0);
    while !search.go_on(&d.s, || {
        reads += 1;
        reads % 11 != 0
    }) {
        rounds += 1;
    }
    assert_eq!((crate::cmd::people_exact::counts(search.found()), rounds), ((336, 588), 93), "in pieces it is the same");
    println!("5,000 contacts: counted in {counted:?}, merged in {merged:?}, undone in {:?}", at.elapsed());
    assert_eq!(d.s.mailbox.contacts.len(), 5_000);
    // (A few seconds; ten times that where the disk is busy. The reads are counted above.)
    assert!((counted + merged).as_secs() < 120, "{counted:?} {merged:?}");
}

/// The kept contact's addresses are changed on the server too before the merge got there: the
/// server's stand, so what was merged into it is back and is not deleted there.
#[test]
fn a_merge_overtaken_on_the_server_brings_the_copies_back() {
    // (Also where the change was sent first, and nobody knows whether it arrived.)
    for wire in [None, Some(Wire::LostWrite), Some(Wire::LostAnswer)] {
        overtaken(wire);
    }
}

fn overtaken(wire: Option<Wire>) {
    let mut d = people("merge-both", &["Ben"]);
    let kept = merge(&mut d, "Ada", &["Ben"]);
    if let Some(wire) = wire {
        assert_eq!(d.send(wire), [CHANGE]);
        restart(&mut d);
    }
    let (href, raw) = d.server.cards.iter().find(|(_, (_, raw))| raw.contains("uid-ada@")).map(|(h, (_, raw))| (h.clone(), raw.clone())).unwrap();
    d.server.put(&href, &raw.replace("uid-ada@example.org", "ada.new@example.org"));
    d.read();
    d.settle();
    assert!(d.server.cards.values().any(|(_, raw)| raw.contains("uid-ben@")), "{wire:?}: Ben's card stays");
    assert_eq!(d.server.cards.len(), 2, "{wire:?}");
    let kept = d.s.mailbox.contact(kept).unwrap();
    assert!(emails(kept).first() == Some(&"ada.new@example.org") && kept.merge_hold.is_none(), "{wire:?}: {kept:?}");
    assert_eq!(emails(kept).len(), if matches!(wire, Some(Wire::LostAnswer)) { 2 } else { 1 }, "the server's stand");
    assert_eq!(d.count("Ben"), (1, 1), "{wire:?}");
}

/// A new contact's card is made at an address chosen here, so a card there has the merge, whether the
/// answer came or not: what somebody changes there afterwards is a later edit of the merged card, and
/// brings nothing back.
#[test]
fn a_later_edit_of_a_new_card_ends_the_same_with_its_answer_or_without() {
    let ends = [Wire::Fine, Wire::LostAnswer].map(|wire| {
        let mut d = people("merge-later", &["Ben"]);
        d.make();
        let kept = merge(&mut d, "Cleo", &["Ben"]);
        assert_eq!(d.send(wire), [DavWriteKind::Create], "{wire:?}");
        let (href, raw) = d.server.cards.iter().find(|(_, (_, raw))| raw.contains("FN:Cleo")).map(|(h, (_, raw))| (h.clone(), raw.clone())).unwrap();
        assert!(raw.contains("uid-ben@example.org"), "the server has the merge: {raw}");
        d.server.put(&href, &raw.replace("uid-ben@example.org", "cleo@example.org"));
        d.read();
        d.settle();
        let kept = d.s.mailbox.contact(kept).unwrap();
        (emails(kept).join(" "), d.count("Cleo"), d.count("Ben"), d.said.clone())
    });
    assert_eq!(ends[0], ("cleo@example.org".to_string(), (1, 1), (0, 0), Vec::new()));
    assert_eq!(ends[0], ends[1]);
}
