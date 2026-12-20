// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Contacts' own pictures: decoded once within the caps, shown in People and on the contact form,
//! and beside mail: from a contact only when the server vouches for them unless the owner turns
//! that off (then as Outlook shows them), to a contact always, never in Junk E-mail.

use mailcraft_engine::Session;
use mailcraft_model::{AccountKind, Contact, ContactPicture, FolderKind, Labeled, Mailbox, Security, Server};
use serde_json::json;

use super::*;
use crate::Services;
use crate::people_view::testing;

const NOW: i64 = 1_791_993_600;
/// The hop at which the account's server took the mail in: what it wrote of it lies above.
const INTAKE: &str = "from mail.sender.example (mail.sender.example [198.51.100.7]) by mx.example.org with ESMTPS id 1";

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(w, h, image::Rgba([30, 120, 200, 255])).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

fn pictured(name: &str, email: &str, bytes: Vec<u8>) -> Contact {
    Contact { display_name: name.into(), emails: vec![Labeled::new("work", email)], picture: ContactPicture::new(bytes), ..Default::default() }
}

/// A mailbox on a mail server (which vouches for senders), with its Inbox and Junk E-mail.
fn mailbox() -> (Mailbox, Id, Id) {
    let mut mailbox = Mailbox::with_local_account("Avery Quinn", "avery@lumen-works.example");
    mailbox.accounts[0].kind = AccountKind::Imap;
    mailbox.accounts[0].incoming = Some(Server { host: "imap.example.org".into(), port: 993, security: Security::Tls });
    let account = mailbox.accounts[0].id;
    let [inbox, junk] = [FolderKind::Inbox, FolderKind::Junk].map(|kind| mailbox.folder_of_kind(account, kind).unwrap());
    (mailbox, inbox, junk)
}

/// Mail in `folder` from `from` to the owner; vouched for by the server when `vouched`.
fn mail(folder: Id, from: &str, vouched: bool) -> Message {
    let verdict = if vouched { "pass" } else { "fail" };
    Message {
        folder,
        from: Address::new("", from),
        to: vec![Address::new("", "avery@lumen-works.example")],
        date: NOW,
        uid: 1,
        headers: vec![
            ("Authentication-Results".into(), format!("mx.example.org; dmarc={verdict} header.from={}", from.rsplit('@').next().unwrap_or(""))),
            ("Received".into(), INTAKE.into()),
        ],
        hops_kept: true,
        ..Default::default()
    }
}

fn app(mailbox: Mailbox) -> MailApp {
    MailApp::new(Session::at(mailbox, NOW, 0), Services::default())
}

/// `look` once a frame for `frames` frames; what the last frame gave.
fn frames<T>(app: &mut MailApp, ctx: &egui::Context, frames: usize, mut look: impl FnMut(&mut MailApp, &egui::Context) -> T) -> Option<T> {
    let mut got = None;
    for _ in 0..frames {
        ctx.run_ui(egui::RawInput::default(), |ui| got = Some(look(app, ui.ctx()))).drop_without_applying_deltas();
    }
    got
}

#[test]
fn a_picture_is_decoded_once_small_and_one_a_frame() {
    let (mut mailbox, _, _) = mailbox();
    let ada = mailbox.add_contact(pictured("Ada", "ada@example.org", png(640, 480)));
    let bo = mailbox.add_contact(pictured("Bo", "bo@example.org", png(8, 8)));
    let mut app = app(mailbox);
    let ctx = egui::Context::default();
    // The first frame decodes one; the other waits for the next.
    let first = frames(&mut app, &ctx, 1, |app, ctx| [of_contact(app, ctx, ada).is_some(), of_contact(app, ctx, bo).is_some()]);
    assert_eq!(first, Some([true, false]));
    let both = frames(&mut app, &ctx, 1, |app, ctx| [of_contact(app, ctx, ada), of_contact(app, ctx, bo)]).unwrap();
    // Kept at most SIDE pixels a side, its proportions as they were.
    assert_eq!(both[0].as_ref().map(|t| t.size()), Some([160, 120]));
    assert_eq!(both[1].as_ref().map(|t| t.size()), Some([8, 8]));
    // Asked again, the same texture: nothing is decoded again.
    let again = frames(&mut app, &ctx, 3, |app, ctx| of_contact(app, ctx, ada)).flatten();
    assert_eq!(again.map(|t| t.id()), both[0].as_ref().map(|t| t.id()));
}

#[test]
fn what_is_no_picture_within_the_caps_keeps_the_initials() {
    let (mut mailbox, _, _) = mailbox();
    let mut truncated = png(32, 32);
    truncated.truncate(40);
    let garbage = [b"\x89PNG\r\n\x1a\n".as_slice(), &[0xAB; 200]].concat();
    let gif_junk = b"GIF89a\xff\xff\xff\xff".to_vec();
    let ids = [truncated, garbage, gif_junk, png(MAX_SIDE + 1, 1), png(1, MAX_SIDE + 1)]
        .into_iter()
        .enumerate()
        .map(|(i, bytes)| mailbox.add_contact(pictured(&format!("P{i}"), &format!("p{i}@example.org"), bytes)))
        .collect::<Vec<_>>();
    // A contact with none at all, and one whose id names nobody.
    let none = mailbox.add_contact(Contact { display_name: "None".into(), ..Default::default() });
    let mut app = app(mailbox);
    let ctx = egui::Context::default();
    let got = frames(&mut app, &ctx, ids.len() + 2, |app, ctx| {
        ids.iter().chain([&none, &987_654]).map(|id| of_contact(app, ctx, *id).is_some()).collect::<Vec<_>>()
    });
    assert_eq!(got, Some(vec![false; ids.len() + 2]));
    // Each was looked at once, and is not decoded again every frame.
    assert_eq!(app.contact_pictures.looks.len(), ids.len());
    assert!(app.contact_pictures.looks.values().all(|(_, look, _)| matches!(look, Look::Broken)));
}

#[test]
fn a_changed_or_removed_picture_is_made_again_or_let_go() {
    let (mut mailbox, _, _) = mailbox();
    let ada = mailbox.add_contact(pictured("Ada", "ada@example.org", png(4, 4)));
    let mut app = app(mailbox);
    let ctx = egui::Context::default();
    assert_eq!(frames(&mut app, &ctx, 1, |app, ctx| of_contact(app, ctx, ada).map(|t| t.size())).flatten(), Some([4, 4]));
    app.session.mailbox.contact_mut(ada).unwrap().picture = ContactPicture::new(png(6, 3));
    assert_eq!(frames(&mut app, &ctx, 1, |app, ctx| of_contact(app, ctx, ada).map(|t| t.size())).flatten(), Some([6, 3]));
    app.session.run("people.delete", &json!({"id": ada})).unwrap();
    assert_eq!(frames(&mut app, &ctx, 1, |app, ctx| contact_of(app, ctx, "ada@example.org")), Some(None));
    assert!(app.contact_pictures.looks.is_empty());
}

#[test]
fn another_mailbox_lets_go_of_the_old_ones_contacts_and_pictures() {
    let (mut mailbox, _, _) = mailbox();
    let ada = mailbox.add_contact(pictured("Ada", "ada@example.org", png(4, 4)));
    let mut app = app(mailbox);
    let ctx = egui::Context::default();
    assert_eq!(frames(&mut app, &ctx, 1, |app, ctx| of_contact(app, ctx, ada).is_some()), Some(true));
    let data = app.session.mailbox.contact(ada).unwrap().picture.as_ref().unwrap().data.clone();
    let contact = std::sync::Arc::downgrade(app.session.mailbox.contacts.get(&ada).unwrap());
    // File › New: nothing asks for a picture again, and the old mailbox goes all the same.
    app.session.mailbox = Default::default();
    assert_eq!(std::sync::Arc::strong_count(&data), 1, "only this test holds the picture now");
    assert!(contact.upgrade().is_none(), "nor is the contact held");
}

#[test]
fn beside_mail_from_them_only_when_vouched_for_unless_turned_off_and_never_in_junk() {
    let (mut mailbox, inbox, junk) = mailbox();
    let account = mailbox.accounts[0].id;
    let under_junk = mailbox.add_folder(account, Some(junk), "Later").unwrap();
    mailbox.add_contact(pictured("Ada", " Ada@Example.org ", png(4, 4)));
    let made_by_agent = mailbox.add_contact(pictured("Cy", "cy@example.org", png(4, 4)));
    mailbox.contact_mut(made_by_agent).unwrap().by_agent = true;
    // (In the mailbox, as mail on the server is.)
    let shown: Vec<Message> = [
        mail(inbox, "ada@example.org", true),
        mail(inbox, "ADA@example.org", false),
        mail(inbox, "cy@example.org", false),
        mail(junk, "ada@example.org", true),
        mail(under_junk, "ada@example.org", true),
        mail(inbox, "stranger@example.net", true),
    ]
    .into_iter()
    .map(|m| {
        let id = mailbox.add_message(m).unwrap();
        (**mailbox.messages.get(&id).unwrap()).clone()
    })
    .collect();
    let mut app = app(mailbox);
    let ctx = egui::Context::default();
    let looked =
        |app: &mut MailApp, ctx: &egui::Context| shown.iter().map(|m| on_mail(app, ctx, m, &m.from, Role::Sender).is_some()).collect::<Vec<_>>();
    // By default only mail the server vouches for as theirs: a forged `From:` (the server says it
    // failed DMARC) keeps the initials, whatever its case. In Junk E-mail or a folder under it,
    // and for a stranger: initials.
    assert!(app.ui.contact_pictures_confirmed);
    assert_eq!(frames(&mut app, &ctx, 3, looked), Some(vec![true, false, false, false, false, false]));
    // Whoever the owner's mail went to has theirs, with no server's word needed (the owner's own
    // mail isn't vouched for: it was never taken in).
    let mut sent = mail(inbox, "avery@lumen-works.example", false);
    sent.to = vec![Address::new("Ada", "ada@example.org")];
    let to = sent.to[0].clone();
    assert_eq!(frames(&mut app, &ctx, 1, |app, ctx| on_mail(app, ctx, &sent, &to, Role::Recipient).is_some()), Some(true));
    // Turned off, as Outlook shows it: vouched for or not, a contact an agent made too; still
    // never in Junk E-mail.
    assert_eq!(app.run("ui.contactPicturesConfirmed", json!({"value": false})).unwrap(), json!({"value": false}));
    assert_eq!(frames(&mut app, &ctx, 3, looked), Some(vec![true, true, true, false, false, false]));
    assert_eq!(frames(&mut app, &ctx, 1, |app, ctx| on_mail(app, ctx, &sent, &to, Role::Recipient).is_some()), Some(true));
    // And on again (no value: a toggle).
    assert_eq!(app.run("ui.contactPicturesConfirmed", json!({})).unwrap(), json!({"value": true}));
    assert_eq!(frames(&mut app, &ctx, 1, looked), Some(vec![true, false, false, false, false, false]));
}

#[test]
fn a_recipient_needs_no_servers_word_even_when_the_sender_has_the_same_address() {
    // The owner's mail to themselves, and the owner one of the contacts: in a sent row the
    // avatar stands for whoever it went to, whose address the sender has too.
    let (mut mailbox, inbox, _) = mailbox();
    mailbox.add_contact(pictured("Avery", "avery@lumen-works.example", png(4, 4)));
    let mut to_self = mail(inbox, "avery@lumen-works.example", false);
    to_self.to = vec![Address::new("Avery", "avery@lumen-works.example")];
    let id = mailbox.add_message(to_self).unwrap();
    let m = (**mailbox.messages.get(&id).unwrap()).clone();
    let mut app = app(mailbox);
    let ctx = egui::Context::default();
    let to = m.to[0].clone();
    let got = frames(&mut app, &ctx, 3, |app, ctx| {
        (on_mail(app, ctx, &m, &to, Role::Recipient).is_some(), on_mail(app, ctx, &m, &m.from, Role::Sender).is_some())
    });
    // As whoever it went to: shown. As its sender, not vouched for: the initials.
    assert_eq!(got, Some((true, false)));
}

#[test]
fn a_value_that_is_not_true_or_false_is_refused_and_changes_nothing() {
    let (mailbox, _, _) = mailbox();
    let mut app = app(mailbox);
    for junk in [json!({"value": "true"}), json!({"value": 1}), json!({"value": "false"}), json!({"value": []})] {
        assert!(app.run("ui.contactPicturesConfirmed", junk.clone()).is_err(), "{junk}");
        assert!(app.ui.contact_pictures_confirmed, "{junk}");
    }
    assert_eq!(app.run("ui.contactPicturesConfirmed", json!({"value": null})).unwrap(), json!({"value": false}));
}

#[test]
fn the_check_is_kept_with_the_settings_and_on_for_settings_saved_before_it() {
    let saved = serde_json::to_value(crate::UiState { contact_pictures_confirmed: false, ..Default::default() }).unwrap();
    assert_eq!(saved["contactPicturesConfirmed"], json!(false));
    let back: crate::UiState = serde_json::from_value(saved.clone()).unwrap();
    assert!(!back.contact_pictures_confirmed);
    // Settings written before the check was there: on.
    let mut older = saved;
    older.as_object_mut().unwrap().remove("contactPicturesConfirmed");
    assert!(serde_json::from_value::<crate::UiState>(older).unwrap().contact_pictures_confirmed);
}

#[test]
fn a_contacts_picture_on_mail_leaves_the_sender_image_rules_as_they_are() {
    // Sender images on, with a host that would answer every address with a picture.
    let (mut mailbox, inbox, junk) = mailbox();
    mailbox.add_contact(pictured("Ada", "ada@example.org", png(4, 4)));
    mailbox.add_contact(Contact { display_name: "Bo".into(), emails: vec![Labeled::new("work", "bo@example.org")], ..Default::default() });
    let shown: Vec<Message> = [mail(inbox, "ada@example.org", false), mail(inbox, "bo@example.org", false), mail(junk, "bo@example.org", true)]
        .into_iter()
        .map(|m| {
            let id = mailbox.add_message(m).unwrap();
            (**mailbox.messages.get(&id).unwrap()).clone()
        })
        .collect();
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let noted = asked.clone();
    let services = Services {
        sender_images: Some(Box::new(move |address: String, _| {
            let (tx, rx) = std::sync::mpsc::channel();
            tx.send(Ok(png(4, 4))).unwrap();
            noted.lock().unwrap().push(address);
            rx
        })),
        ..Default::default()
    };
    let mut app = MailApp::new(Session::at(mailbox, NOW, 0), services);
    app.ui.sender_images = true;
    // (With the contacts' own pictures shown as Outlook shows them.)
    app.ui.contact_pictures_confirmed = false;
    let ctx = egui::Context::default();
    let looked = |app: &mut MailApp, ctx: &egui::Context| {
        shown
            .iter()
            .map(|m| (on_mail(app, ctx, m, &m.from, Role::Sender).is_some(), crate::sender_images::picture(app, ctx, m, &m.from).is_some()))
            .collect::<Vec<_>>()
    };
    let got = frames(&mut app, &ctx, 4, looked);
    // Ada's own picture is shown although the server didn't vouch for her; a picture from the web
    // still needs its word, and is never asked for Junk E-mail: nobody was asked anything.
    assert_eq!(got, Some(vec![(true, false), (false, false), (false, false)]));
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn people_draws_the_picture_in_place_of_the_initials_and_the_form_shows_it() {
    use egui_kittest::kittest::Queryable;
    let mut mailbox = mailcraft_engine::sample::mailbox(testing::now(), 0);
    let id = mailbox.add_contact(pictured("Aaron Abbott", "aaron@example.org", png(64, 64)));
    let plain = mailbox.add_contact(Contact { display_name: "Aaron Able".into(), ..Default::default() });
    let mut w = testing::window_on(mailbox, "view.people");
    w.state_mut().run("people.select", json!({"id": id})).unwrap();
    w.run_steps(4);
    // Its picture was drawn in the frame just shown (the row's and the card's); the contact
    // without one has none to draw.
    let frame = images::frame(&w.ctx);
    let drawn = |w: &testing::Window, id: Id| {
        w.state().contact_pictures.looks.get(&id).is_some_and(|(_, look, used)| matches!(look, Look::Ready(_)) && *used + 1 >= frame)
    };
    assert!(drawn(&w, id));
    assert!(!w.state().contact_pictures.looks.contains_key(&plain));
    // The contact form shows it too.
    testing::key(&mut w, egui::Key::Enter);
    w.run_steps(5);
    assert_eq!(testing::dialog(&w), Some("editContact"));
    assert!(w.query_by_label("Picture").is_some());
}
