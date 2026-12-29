// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The recipient lines go by the address list the window holds (#3181): what they show of it, that
//! nothing is asked of anybody for it, and that it isn't shown to who types over the control
//! channel.

use std::sync::{Arc, Mutex};

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use mailcraft_engine::Session;
use mailcraft_model::sync::{DirectoryPerson, EwsAddressList, EwsResolveResult};
use mailcraft_model::{Address, FolderKind, Mailbox, Message};
use serde_json::json;

use crate::address_book::FRESH_MS;
use crate::dialogs::Dialog;
use crate::forms::Form;
use crate::{MailApp, Services};

/// Wednesday 2026-10-14 16:00 UTC.
const NOW: i64 = 1_791_993_600;

type Window = Harness<'static, MailApp>;
/// How many requests the host was given.
type Asked = Arc<Mutex<usize>>;

fn person(name: &str, email: &str) -> DirectoryPerson {
    DirectoryPerson { name: name.into(), email: email.into(), ..Default::default() }
}

/// A window on an Exchange server account whose owner wrote to Alan, who isn't in the list the
/// host has (Ada and the owner), three days ago; the list downloaded, the Address Book `opened` for
/// it or not. Asked whether anybody has Alan's address, the server says that nobody does.
fn window(opened: bool) -> (Window, Asked) {
    let mut app = MailApp::new(Session::at(Mailbox::with_local_account("", ""), NOW, 0), Services::default());
    app.autosave = false;
    let added = app
        .execute(
            "account.add",
            json!({"email": "me@example.org", "kind": "exchange", "ews": {"url": "https://exchange.example.org/EWS/Exchange.asmx"}}),
        )
        .unwrap();
    let account = added["id"].as_u64().unwrap();
    app.passwords.insert(account, "an invented password".into());
    let folder = app.session.mailbox.folder_of_kind(account, FolderKind::Sent).unwrap();
    let to = vec![Address::new("Alan Turing", "alan@example.org")];
    let date = NOW - 3 * 86_400;
    app.session.mailbox.add_message(Message { account, folder, to, date, ..Default::default() }).unwrap();
    app.session.mailbox_changed();
    let asked = Asked::default();
    let log = asked.clone();
    app.services.ews_resolve = Some(Box::new(move |job| {
        let (tx, rx) = std::sync::mpsc::channel();
        if !job.request.exist.is_empty() {
            assert_eq!(job.request.exist, ["alan@example.org"]);
            tx.send(EwsResolveResult::default()).unwrap();
            return rx;
        }
        *log.lock().unwrap() += 1;
        assert!(job.request.address_list, "no name is ever looked up");
        let people = [person("Ada Lovelace", "ada@example.org"), person("Avery Quinn", "me@example.org")];
        let list = EwsAddressList { name: "Address list".into(), sequence: 3, people: people.map(Arc::new).into(), more: false, own_addresses: None };
        tx.send(EwsResolveResult { address_list: Some(list), ..Default::default() }).unwrap();
        rx
    }));
    let mut h = Harness::builder().with_accessibility_check(false).allow_missing_glyphs().with_size(egui::vec2(1280.0, 800.0)).build_ui_state(
        |ui, app: &mut MailApp| {
            let ctx = ui.ctx().clone();
            app.logic(&ctx);
            app.ui(ui);
        },
        app,
    );
    if opened {
        h.state_mut().execute("people.addressBook", json!({})).unwrap();
        h.run_steps(4);
        h.state_mut().execute("view.mail", json!({})).unwrap();
    }
    let begun = std::time::Instant::now();
    while h.state().address_lists.iter().all(|l| l.named.is_none()) {
        assert!(begun.elapsed().as_secs() < 10, "the list is laid out");
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run_steps(1);
    }
    h.state_mut().execute("mail.new", json!({})).unwrap();
    // (Commands aren't the owner's hand: a few frames, and it is.)
    h.run_steps(8);
    (h, asked)
}

fn typed(h: &mut Window, text: &str) {
    h.event(egui::Event::Text(text.into()));
    h.run_steps(6);
}

/// The To line after Enter, which takes the first one offered.
fn taken(h: &mut Window) -> String {
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    h.state().session.compose.as_ref().map(|c| c.to.clone()).unwrap()
}

#[test]
fn a_colleague_never_written_to_is_offered_and_nothing_is_asked_for_it() {
    let (mut h, asked) = window(true);
    typed(&mut h, "ada");
    assert_eq!(taken(&mut h), "Ada Lovelace <ada@example.org>; ");
    assert_eq!(*asked.lock().unwrap(), 1, "the download, and nothing since");
}

#[test]
fn somebody_who_has_left_is_offered_only_while_the_list_cant_say_so() {
    let (mut h, _) = window(true);
    typed(&mut h, "alan");
    assert_eq!(taken(&mut h), "alan");
    // The server hasn't confirmed the list for two days: it leaves nobody out.
    let (mut h, _) = window(true);
    h.state_mut().address_lists[0].confirmed_ms -= FRESH_MS + 1000.0;
    typed(&mut h, "alan");
    assert_eq!(taken(&mut h), "Alan Turing <alan@example.org>; ");
}

#[test]
fn the_list_that_came_by_itself_counts_with_no_address_book_opened() {
    let (mut h, asked) = window(false);
    typed(&mut h, "ada");
    assert_eq!(taken(&mut h), "Ada Lovelace <ada@example.org>; ");
    assert_eq!(*asked.lock().unwrap(), 1, "the download when the window started, and nothing for what is typed");
    let (mut h, _) = window(false);
    typed(&mut h, "alan");
    assert_eq!(taken(&mut h), "alan", "who has left isn't offered");
}

/// A password that isn't there yet, or none of the list for another reason: typing asks for
/// nothing, and leaves nobody out.
#[test]
fn typing_never_asks_for_a_list_that_has_not_come() {
    let (mut h, asked) = window(false);
    h.state_mut().address_lists.clear();
    h.state_mut().passwords.clear();
    h.run_steps(2);
    typed(&mut h, "alan");
    assert_eq!(taken(&mut h), "Alan Turing <alan@example.org>; ");
    assert_eq!(*asked.lock().unwrap(), 1);
    assert!(h.state().dialog.is_none());
}

/// What an agent types in the window is offered nobody of the list, however long it stands
/// there; what the owner types next is.
#[test]
fn who_types_over_the_control_channel_is_not_shown_the_list() {
    let (mut h, _) = window(false);
    let answer = h.state_mut().execute("compose.suggest", json!({"query": "ad"})).unwrap();
    assert!(!answer.to_string().contains("ada@example.org"), "{answer}");
    h.state_mut().touch_control();
    typed(&mut h, "ad");
    h.run_steps(20);
    let shown = |h: &Window| h.query_all_by_label_contains("ada@example.org").count();
    assert_eq!(shown(&h), 0);
    typed(&mut h, "a");
    assert_eq!(shown(&h), 1);
    assert_eq!(taken(&mut h), "Ada Lovelace <ada@example.org>; ");
}

#[test]
fn a_meetings_attendees_are_offered_the_same() {
    let (mut h, _) = window(true);
    h.state_mut().execute("ui.dialog", json!({"name": "meeting"})).unwrap();
    h.run_steps(8);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    typed(&mut h, "ada");
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
    let Some(Dialog::Form(Form::Event(form))) = &h.state().dialog else { panic!("the meeting's form is open") };
    assert_eq!(form.command().1["attendees"], json!("Ada Lovelace <ada@example.org>; "));
}
