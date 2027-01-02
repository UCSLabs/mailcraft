// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! People › Merge Duplicates (#506): what opens the dialog, the contacts picked together, the
//! contacts left out of a merge, and Enter, which never merges.

use egui_kittest::Harness;
use mailcraft_engine::Session;
use mailcraft_model::{Contact, Id, Labeled};
use serde_json::json;

use super::MergeContacts;
use crate::dialogs::Dialog;
use crate::{MailApp, Services};

const NOW: i64 = 1_791_990_000;

fn app() -> MailApp {
    let mut app = MailApp::new(Session::at(mailcraft_engine::sample::mailbox(NOW, 0), NOW, 0), Services::default());
    app.autosave = false;
    app.session.driver.set_auto_sync(false);
    app
}

/// Three contacts with one address: a group of three.
fn three(app: &mut MailApp) -> Vec<Id> {
    (0..3)
        .map(|i| {
            app.session.mailbox.add_contact(Contact {
                first: "Rowan".into(),
                last: format!("Dup{i}"),
                emails: vec![Labeled::new("work", "rowan@dup.example")],
                ..Default::default()
            })
        })
        .collect()
}

#[test]
fn merge_without_a_kept_contact_opens_the_dialog_and_changes_nothing() {
    let mut app = app();
    let before = app.session.mailbox.contacts.clone();
    assert_eq!(app.run("people.merge", json!({})).unwrap(), json!({"pending": "mergeContacts"}));
    assert!(matches!(app.dialog, Some(Dialog::MergeContacts(_))));
    assert_eq!(app.session.mailbox.contacts, before);
}

#[test]
fn picking_with_ctrl_gathers_contacts_and_a_plain_selection_ends_it() {
    let mut app = app();
    let ids: Vec<u64> = app.session.mailbox.contacts.keys().copied().take(3).collect();
    let _ = app.execute("people.select", json!({"id": ids[0]}));
    crate::people_view::pick(&mut app, ids[1]);
    crate::people_view::pick(&mut app, ids[2]);
    assert_eq!(app.people_picked, ids);
    assert_eq!(app.session.sel.contact, Some(ids[2]));
    assert_eq!(crate::ribbon::merge_params(&app), json!({"ids": ids}));
    // Taken out again, down to one: nothing is picked together any more.
    crate::people_view::pick(&mut app, ids[2]);
    crate::people_view::pick(&mut app, ids[1]);
    assert!(app.people_picked.is_empty());
    crate::people_view::pick(&mut app, ids[1]);
    let _ = app.execute("people.select", json!({"id": ids[2]}));
    crate::people_view::keep_picked(&mut app);
    assert!(app.people_picked.is_empty());
    assert_eq!(crate::ribbon::merge_params(&app), json!({}));
}

#[test]
fn a_contact_unticked_is_left_as_it_is() {
    let mut app = app();
    let ids = three(&mut app);
    let mut d = MergeContacts::open(&app, &json!({"ids": ids})).unwrap();
    let keep = d.keep;
    let out = *ids.iter().find(|id| **id != keep).unwrap();
    let merged = *ids.iter().find(|id| **id != keep && **id != out).unwrap();
    let left = app.session.mailbox.contact(out).cloned();
    d.left_out.insert(out);
    // The kept one can't be left out.
    d.left_out.insert(keep);
    assert_eq!(d.others(), vec![merged]);
    assert!(d.press_merge(&mut app), "{}", d.error);
    assert!(app.session.mailbox.contact(merged).is_none());
    assert!(app.session.mailbox.contact(keep).is_some());
    assert_eq!(app.session.mailbox.contact(out).cloned(), left);
}

#[test]
fn picked_contacts_that_are_gone_are_said_not_merged_silently() {
    let mut app = app();
    let ids = three(&mut app);
    let mut d = MergeContacts::open(&app, &json!({"ids": ids[..2]})).unwrap();
    app.session.mailbox.remove_contact(ids[1]).unwrap();
    app.session.mailbox.remove_contact(ids[0]).ok();
    assert!(!d.press_merge(&mut app));
    assert!(d.error.contains("Fewer than two"), "{}", d.error);
    // Opened on picks of which fewer than two are left: it says so.
    let d = MergeContacts::open(&app, &json!({"ids": [ids[0], ids[1], ids[2]]})).unwrap();
    assert!(d.groups.is_empty() && d.note.contains("Fewer than two"));
}

#[test]
fn enter_doesnt_merge() {
    let mut app = app();
    let ids = three(&mut app);
    let before = app.session.mailbox.contacts.clone();
    app.run("people.merge", json!({"ids": ids})).unwrap();
    let mut h = crate::testing::TestWindow::new(1280.0, 900.0).show(app);
    h.run_steps(4);
    assert!(matches!(h.state().dialog, Some(Dialog::MergeContacts(_))));
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().session.mailbox.contacts, before);
    assert!(matches!(h.state().dialog, Some(Dialog::MergeContacts(_))));
}

/// Three contacts of one address, `who`.
fn copies(app: &mut MailApp, who: &str) -> Vec<Id> {
    (0..3)
        .map(|i| {
            app.session.mailbox.add_contact(Contact {
                first: who.into(),
                last: format!("Copy{i}"),
                emails: vec![Labeled::new("work", format!("{}@dup.example", who.to_lowercase()))],
                ..Default::default()
            })
        })
        .collect()
}

/// The window, with Merge Duplicates open over it.
fn window(mut app: MailApp) -> Harness<'static, MailApp> {
    app.run("people.merge", json!({})).unwrap();
    let mut h = crate::testing::TestWindow::new(1280.0, 900.0).show(app);
    h.run_steps(4);
    h
}

fn click_merge(h: &mut Harness<'static, MailApp>) {
    use egui_kittest::kittest::Queryable as _;
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Merge").click();
    h.run_steps(4);
}

fn kept(h: &Harness<'static, MailApp>) -> Id {
    match &h.state().dialog {
        Some(Dialog::MergeContacts(d)) => d.keep,
        _ => 0,
    }
}

#[test]
fn a_contact_that_goes_while_the_dialog_is_open_is_left_out_and_merge_still_works() {
    let mut app = app();
    let ids = three(&mut app);
    let mut h = window(app);
    let keep = kept(&h);
    let (gone, other): (Id, Id) = {
        let rest: Vec<Id> = ids.iter().copied().filter(|id| *id != keep).collect();
        (rest[0], rest[1])
    };
    // A Send/Receive or an undo takes one away under the dialog.
    h.state_mut().session.run("people.delete", &json!({"id": gone})).unwrap();
    h.run_steps(4);
    click_merge(&mut h);
    let mailbox = &h.state().session.mailbox;
    assert!(mailbox.contact(keep).is_some() && mailbox.contact(other).is_none(), "{:?}", h.state().status_msg);
}

#[test]
fn enter_after_a_merge_doesnt_merge_the_next_group() {
    let mut app = app();
    let first = copies(&mut app, "Rowan");
    let second = copies(&mut app, "Sasha");
    let mut h = window(app);
    click_merge(&mut h);
    assert_eq!(first.iter().filter(|id| h.state().session.mailbox.contact(**id).is_some()).count(), 1);
    for key in [egui::Key::Enter, egui::Key::Space] {
        h.key_press(key);
        h.run_steps(4);
    }
    assert!(second.iter().all(|id| h.state().session.mailbox.contact(*id).is_some()));
}

#[test]
fn unticking_a_contact_drops_the_fields_chosen_from_it() {
    let mut app = app();
    let ids = three(&mut app);
    let mut d = MergeContacts::open(&app, &json!({"ids": ids})).unwrap();
    let out = *ids.iter().find(|id| **id != d.keep).unwrap();
    d.picks.insert("last".into(), super::Pick::From(out));
    d.picks.insert("emails".into(), super::Pick::All);
    d.leave_out(out);
    assert_eq!(d.picks.keys().collect::<Vec<_>>(), ["emails"]);
}

#[test]
fn every_exact_copy_goes_with_one_click_and_the_groups_left_follow() {
    use egui_kittest::kittest::Queryable as _;
    let mut app = app();
    let same = |first: &str| Contact { first: first.into(), emails: vec![Labeled::new("work", "exact@dup.example")], ..Default::default() };
    let copies: Vec<Id> = (0..3).map(|_| app.session.mailbox.add_contact(same("Rowan"))).collect();
    let other = app.session.mailbox.add_contact(same("R."));
    let before = app.session.mailbox.contacts.clone();
    // Contacts picked together are merged alone.
    let picked = MergeContacts::open(&app, &json!({"ids": copies})).unwrap();
    assert!(picked.picked && picked.exact.counted == Some((1, 2)));
    let mut h = window(app);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    assert_eq!(h.state().session.mailbox.contacts, before);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Merge All 2 Exact Copies").click();
    h.run_steps(4);
    let here = |h: &Harness<'static, MailApp>| h.state().session.mailbox.contacts.keys().copied().collect::<Vec<_>>();
    assert!(here(&h).contains(&copies[0]) && here(&h).contains(&other) && !here(&h).contains(&copies[1]) && !here(&h).contains(&copies[2]));
    assert!(h.query_by_label("Merge All 2 Exact Copies").is_none());
    // The two that aren't the same are the group shown now; the keyboard merges neither.
    assert_eq!(kept(&h), copies[0]);
    for key in [egui::Key::Enter, egui::Key::Space] {
        h.key_press(key);
        h.run_steps(4);
    }
    assert!(here(&h).contains(&other));
    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.run_steps(4);
    assert_eq!(h.state().session.mailbox.contacts, before);
    assert!(h.query_by_label("Merge All 2 Exact Copies").is_some(), "counted again");
}

/// An address book that may only be read has no copies to merge; when its server lets it be changed
/// while the window is open, and nothing else is new, they are counted.
#[test]
fn the_copies_of_an_address_book_are_counted_once_it_may_be_changed() {
    use mailcraft_model::{DavAsk, DavCalendar, DavChange, DavDownload, DavListing, DavRead, DavReadState};
    let dir = std::env::temp_dir().join(format!("mailcraft-merge-rights-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut app = app();
    app.session.path = Some(dir.join("box.mailcraft"));
    (app.session.dav_enabled, app.session.dav_writes) = (true, true);
    let account = json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}});
    let id = app.execute("account.add", account).unwrap()["id"].as_u64().unwrap();
    let book = "https://cards.example.org/ada/people/";
    app.execute("account.davSet", json!({"id": id, "contactHomes": ["https://cards.example.org/ada/"]})).unwrap();
    mailcraft_engine::cmd::dav_account::answer_sending(&mut app.session, id, Some(true), Some(true)).unwrap();
    let asked = app.session.run("sync.davRequest", &json!({"contacts": true, "account": id})).unwrap();
    let ask: DavAsk = serde_json::from_value(asked["ask"].clone()).unwrap();
    let take = |app: &mut MailApp, read_only: bool, collections: Vec<DavRead>| {
        let calendars = vec![DavCalendar { href: book.into(), name: "People".into(), read_only, ..Default::default() }];
        let download = DavDownload {
            account: id,
            email: ask.email.clone(),
            server: ask.server.clone(),
            generation: ask.generation,
            contacts: true,
            listing: Some(DavListing { calendars, complete: true, capped: false }),
            collections,
            ..Default::default()
        };
        app.session.run("sync.applyDav", &json!({"result": download})).unwrap();
    };
    let cards = ["a", "b"].map(|name| {
        let raw = format!("BEGIN:VCARD\r\nVERSION:3.0\r\nUID:{name}\r\nFN:Grace Example\r\nEND:VCARD\r\n");
        DavChange { href: format!("{book}{name}.vcf"), etag: format!("\"{name}\""), raw: Some(raw), gone: false }
    });
    let members = Some(cards.iter().map(|c| c.href.clone()).collect());
    let read = DavRead { href: book.into(), state: DavReadState::Read, complete: true, changes: cards.into(), members, ..Default::default() };
    take(&mut app, true, vec![read]);
    let counted = |d: &mut MergeContacts, app: &MailApp| {
        while !d.exact.refresh(app) {}
        d.exact.counted
    };
    let mut d = MergeContacts::open(&app, &json!({})).unwrap();
    assert_eq!(counted(&mut d, &app), Some((0, 0)));
    for (read_only, count) in [(false, (1, 1)), (true, (0, 0))] {
        take(&mut app, read_only, Vec::new());
        assert_eq!(counted(&mut d, &app), Some(count), "read only: {read_only}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn copies_without_an_address_have_the_button_too() {
    use egui_kittest::kittest::Queryable as _;
    let mut app = app();
    for _ in 0..2 {
        app.session.mailbox.add_contact(Contact { first: "Nameonly".into(), ..Default::default() });
    }
    let mut h = window(app);
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Merge 1 Exact Copy").click();
    h.run_steps(4);
    assert_eq!(h.state().session.mailbox.contacts.values().filter(|c| c.first == "Nameonly").count(), 1);
    assert!(matches!(h.state().dialog, Some(Dialog::MergeContacts(_))));
}

#[test]
fn a_contact_that_goes_with_more_than_the_window_shows_is_named() {
    use egui_kittest::kittest::Queryable as _;
    let mut app = app();
    let png = [b"\x89PNG\r\n\x1a\n".as_slice(), &[1; 40]].concat();
    let picture = |byte: u8| mailcraft_model::ContactPicture::new([png.as_slice(), &[byte]].concat());
    let same = |picture| Contact { first: "Rowan".into(), emails: vec![Labeled::new("work", "two@dup.example")], picture, ..Default::default() };
    let ids: Vec<Id> = [1, 1, 2].map(|byte| app.session.mailbox.add_contact(same(picture(byte)))).to_vec();
    let mut h = window(app);
    let more = "Rowan may have details that aren't shown here. They are deleted with it.";
    let nothing = "Their details are the same; the kept contact loses nothing.";
    assert_eq!(kept(&h), ids[0]);
    assert!(h.query_all_by_label(more).count() == 1 && h.query_by_label(nothing).is_none(), "only the one with another picture");
    let Some(Dialog::MergeContacts(d)) = &mut h.state_mut().dialog else { panic!() };
    d.leave_out(ids[2]);
    h.run_steps(4);
    assert!(h.query_by_label(more).is_none() && h.query_by_label(nothing).is_some());
}
