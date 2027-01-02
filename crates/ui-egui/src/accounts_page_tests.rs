// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! File › Accounts (#798): the accounts on the left in the folder pane's order, the chosen one's
//! tabs on the right: General, whose settings take effect at once, and Connection and Automatic
//! Replies, whose changes wait for the Save at the foot of the page.

use egui::{Pos2, pos2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use mailcraft_model::Id;
use serde_json::{Value, json};

use crate::people_view::testing::{self, Window};

/// The window on the sample mailbox, nothing over it.
fn window() -> Window {
    let mut w = testing::window("view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all": true})).unwrap();
    w.run_steps(2);
    w
}

fn add(w: &mut Window, params: Value) -> Id {
    let id = w.state_mut().execute("account.add", params).unwrap()["id"].as_u64().unwrap();
    w.run_steps(2);
    id
}

/// `ui.backstage` on File › Accounts, with `p` added (an account, a tab).
fn accounts(w: &mut Window, p: Value) -> Result<Value, String> {
    let mut params = json!({"value": true, "page": "accounts"});
    if let (Some(params), Value::Object(p)) = (params.as_object_mut(), p) {
        params.extend(p);
    }
    let answer = w.state_mut().execute("ui.backstage", params);
    w.run_steps(3);
    answer
}

fn row(w: &Window, id: Id) -> egui::Rect {
    w.state().hit.rect("accountsRow", id).unwrap_or_else(|| panic!("no row for {id}"))
}

fn owners(w: &Window) -> Vec<Id> {
    crate::nav::owners(&w.state().session.mailbox)
}

fn in_view(w: &Window) -> (Option<u64>, Option<String>) {
    let shown = crate::accounts_page::in_view(w.state());
    (shown["account"].as_u64(), shown["tab"].as_str().map(str::to_string))
}

/// An account has the tabs its kind has: Connection where it has an address (one on this computer
/// is given its servers there), a shared mailbox no Categories (its list is its owner's), Automatic
/// Replies only where they can be set.
#[test]
fn each_account_has_the_tabs_its_kind_has() {
    let mut w = window();
    let first = w.state().session.mailbox.accounts[0].id;
    let answer = accounts(&mut w, json!({})).unwrap();
    assert_eq!(answer["account"], first, "the default account, the first time");
    assert_eq!(answer["tab"], "general");
    assert_eq!(answer["tabs"], json!(["general", "connection", "categories"]), "the sample's mailbox, on this computer");
    let microsoft = add(&mut w, json!({"email": "nora@northwind.example", "kind": "microsoft", "auth": "oauth2", "directory": "organisation"}));
    let shared = w.state_mut().execute("account.addSharedMailbox", json!({"account": microsoft, "address": "team@northwind.example"})).unwrap()["id"]
        .as_u64()
        .unwrap();
    assert_eq!(accounts(&mut w, json!({"account": shared})).unwrap()["tabs"], json!(["general"]));
    // Automatic Replies where MailCraft can read and set them.
    let setting = mailcraft_model::auto_replies::AutoReplies::from_graph(&json!({"status": "disabled"}));
    w.state_mut().stand_in_auto_replies(microsoft, &setting, true).unwrap();
    let answer = accounts(&mut w, json!({"account": microsoft, "tab": "automaticReplies"})).unwrap();
    assert_eq!(answer["tabs"], json!(["general", "connection", "automaticReplies", "categories"]));
    assert_eq!(answer["tab"], "automaticReplies");
    assert!(w.query_by_label("Send automatic replies").is_some(), "the window's form, here");
    // Another account opens on General, unless a tab is named.
    assert_eq!(accounts(&mut w, json!({"account": first})).unwrap()["tab"], "general");
    assert_eq!(accounts(&mut w, json!({"tab": "categories"})).unwrap()["tab"], "categories");
    // Closed and opened again, File › Accounts shows what it showed.
    w.state_mut().execute("ui.backstage", json!({"value": false})).unwrap();
    w.run_steps(2);
    assert_eq!(accounts(&mut w, json!({})).unwrap()["tab"], "categories");
}

/// An agent is told what isn't there, and nothing changes.
#[test]
fn an_account_or_a_tab_that_isnt_there_is_refused() {
    let mut w = window();
    let imap =
        add(&mut w, json!({"email": "ivan@mail.example", "incoming": {"host": "imap.mail.example"}, "outgoing": {"host": "smtp.mail.example"}}));
    accounts(&mut w, json!({"account": imap})).unwrap();
    let e = accounts(&mut w, json!({"account": 9999})).unwrap_err();
    assert!(e.contains("No account with id 9999"), "{e}");
    let e = accounts(&mut w, json!({"tab": "automaticReplies"})).unwrap_err();
    assert!(e.contains("This account has no Automatic Replies tab"), "{e}");
    let e = accounts(&mut w, json!({"tab": "nothing"})).unwrap_err();
    assert!(e.contains("no account tab"), "{e}");
    // One of the wrong type is refused, never taken as the one in view.
    for bad in [json!({"account": imap.to_string()}), json!({"account": 1.5}), json!({"account": null})] {
        let e = accounts(&mut w, bad.clone()).unwrap_err();
        assert!(e.contains("`account`"), "{bad}: {e}");
    }
    let e = accounts(&mut w, json!({"tab": 1})).unwrap_err();
    assert!(e.contains("`tab`"), "{e}");
    // A whole number written with a point is that number, as every command reads it.
    assert_eq!(accounts(&mut w, json!({"account": imap as f64})).unwrap()["account"], imap);
    // An online archive has no page of its own.
    let exchange = mailcraft_model::Account {
        email: "ada@corp.example".into(),
        kind: mailcraft_model::AccountKind::Exchange,
        ews: Some(mailcraft_model::EwsServer { url: "https://mail.example.org/EWS/Exchange.asmx".into(), ..Default::default() }),
        ..Default::default()
    };
    let owner = w.state_mut().session.mailbox.add_account(exchange);
    let archive = w.state_mut().session.mailbox.add_archive(owner).unwrap();
    let e = accounts(&mut w, json!({"account": archive})).unwrap_err();
    assert!(e.contains("online archive"), "{e}");
    assert_eq!(in_view(&w), (Some(imap), Some("general".into())));
}

/// The list has the folder pane's order, each shared mailbox right under the account it is opened
/// through, set in; a click shows an account; its shared mailboxes are a click away on its General.
#[test]
fn the_list_follows_the_folder_pane_and_a_click_shows_an_account() {
    let mut w = window();
    let first = w.state().session.mailbox.accounts[0].id;
    let microsoft = add(&mut w, json!({"email": "nora@northwind.example", "kind": "microsoft", "auth": "oauth2", "directory": "organisation"}));
    let imap =
        add(&mut w, json!({"email": "ivan@mail.example", "incoming": {"host": "imap.mail.example"}, "outgoing": {"host": "smtp.mail.example"}}));
    let shared = w.state_mut().execute("account.addSharedMailbox", json!({"account": microsoft, "address": "team@northwind.example"})).unwrap()["id"]
        .as_u64()
        .unwrap();
    accounts(&mut w, json!({})).unwrap();
    let tops: Vec<f32> = [first, microsoft, shared, imap].iter().map(|id| row(&w, *id).min.y).collect();
    assert!(tops.windows(2).all(|p| p[0] < p[1]), "{tops:?}");
    assert!(row(&w, shared).min.x > row(&w, microsoft).min.x, "set in under its account");
    let at = row(&w, imap).center();
    testing::click(&mut w, at, egui::PointerButton::Primary, 1);
    w.run_steps(2);
    assert_eq!(in_view(&w).0, Some(imap));
    accounts(&mut w, json!({"account": microsoft})).unwrap();
    // (The last of the two: the list's row is the first.)
    w.query_all_by_role_and_label(egui::accesskit::Role::Button, "team@northwind.example").last().expect("on its General").scroll_to_me();
    // (Scrolled there over a few frames.)
    w.run_steps(30);
    let link = w.state().hit.rect("accountsShared", shared).expect("its shared mailbox, on its General");
    testing::click(&mut w, link.center(), egui::PointerButton::Primary, 1);
    w.run_steps(2);
    assert_eq!(in_view(&w).0, Some(shared));
}

/// Right-click: Move Up and Move Down, as in the folder pane (#702); the first can't go up.
#[test]
fn move_up_and_move_down_on_an_accounts_menu() {
    let mut w = window();
    let first = w.state().session.mailbox.accounts[0].id;
    let work = add(&mut w, json!({"email": "work@example.org"}));
    let home = add(&mut w, json!({"email": "home@example.org"}));
    accounts(&mut w, json!({})).unwrap();
    let at = row(&w, first).center();
    testing::click(&mut w, at, egui::PointerButton::Secondary, 1);
    w.run_steps(2);
    assert!(w.get_by_label("Move Up").accesskit_node().is_disabled(), "the first can't go up");
    w.get_by_label("Move Down").click();
    w.run_steps(3);
    assert_eq!(owners(&w), [work, first, home]);
    let at = row(&w, home).center();
    testing::click(&mut w, at, egui::PointerButton::Secondary, 1);
    w.run_steps(2);
    w.get_by_label("Move Up").click();
    w.run_steps(3);
    assert_eq!(owners(&w), [work, home, first]);
}

/// The pointer pressed at `from` and moved to `to` a step a frame, still held.
fn press_and_move(w: &mut Window, from: Pos2, to: Pos2) {
    w.run_steps(45);
    w.event(egui::Event::PointerMoved(from));
    w.step();
    w.event(egui::Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::NONE });
    w.step();
    for k in 1..=6 {
        w.event(egui::Event::PointerMoved(from + (to - from) * (k as f32 / 6.0)));
        w.step();
    }
}

fn let_go(w: &mut Window, at: Pos2) {
    w.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: egui::Modifiers::NONE });
    w.run_steps(3);
}

/// An account dragged up the list goes where the line shows, and the folder pane has it there too;
/// let go outside the list, it stays where it was.
#[test]
fn an_account_is_dragged_up_the_list() {
    let mut w = window();
    let first = w.state().session.mailbox.accounts[0].id;
    let work = add(&mut w, json!({"email": "work@example.org"}));
    let home = add(&mut w, json!({"email": "home@example.org"}));
    accounts(&mut w, json!({})).unwrap();
    let from = row(&w, home).center();
    let to = pos2(from.x, row(&w, work).min.y + 6.0);
    press_and_move(&mut w, from, to);
    assert!(w.state().hit.rect("accountsGap", 1).is_some(), "the line in the gap above Work");
    let_go(&mut w, to);
    assert_eq!(owners(&w), [first, home, work]);
    assert!(w.state().hit.rect("accountsGap", 1).is_none(), "no line once let go");
    // Let go over the account's page: nothing moves.
    let from = row(&w, work).center();
    let outside = pos2(row(&w, work).max.x + 300.0, row(&w, first).center().y);
    press_and_move(&mut w, from, outside);
    let_go(&mut w, outside);
    assert_eq!(owners(&w), [first, home, work]);
}

/// In a narrow window the list is a drop-down over the tabs, with Add Account beside it.
#[test]
fn a_narrow_window_has_a_drop_down_for_the_accounts() {
    let mut w = window();
    let first = w.state().session.mailbox.accounts[0].id;
    accounts(&mut w, json!({})).unwrap();
    assert!(w.state().hit.rect("accountsRow", first).is_some());
    assert!(w.state().hit.rect("accountsPicker", 0).is_none());
    w.set_size(egui::vec2(760.0, 800.0));
    w.run_steps(3);
    assert!(w.state().hit.rect("accountsRow", first).is_none());
    let picker = w.state().hit.rect("accountsPicker", 0).expect("the drop-down");
    let tab = w.state().hit.rect("accountsTab", 0).expect("General");
    assert!(picker.max.y <= tab.min.y, "over the tabs");
    assert!(w.query_by_label("Add Account").is_some());
}

/// Type `text` into the field that holds `value`.
fn type_into(w: &mut Window, value: &str, text: &str) {
    w.query_all_by_value(value).find(|n| n.accesskit_node().role() == egui::accesskit::Role::TextInput).expect(value).focus();
    w.run_steps(2);
    w.event(egui::Event::Text(text.into()));
    w.run_steps(3);
}

/// An account with a server of its own, on its Connection tab.
fn work(w: &mut Window) -> Id {
    let work = add(w, json!({"email": "work@example.org", "incoming": {"host": "imap.work.example"}, "outgoing": {"host": "smtp.work.example"}}));
    accounts(w, json!({"account": work, "tab": "connection"})).unwrap();
    work
}

/// The incoming server of `id`, as saved.
fn host_of(w: &Window, id: Id) -> String {
    w.state().session.mailbox.account(id).and_then(|a| a.incoming.as_ref()).map(|s| s.host.clone()).unwrap_or_default()
}

/// The question's button `kind` (`unsavedSave`, `unsavedDiscard`, `unsavedCancel`).
fn answer(w: &mut Window, kind: &str) {
    // (Don't Save answers once the question could be read.)
    w.run_steps(65);
    let at = w.state().hit.rect(kind, u64::MAX).unwrap_or_else(|| panic!("no question ({kind})")).center();
    testing::click(w, at, egui::PointerButton::Primary, 1);
    w.run_steps(3);
}

/// Settings changed and not saved: choosing another account asks first, as a window does;
/// Don't Save goes on, and an agent's `ui.backstage` that would leave them is refused.
#[test]
fn unsaved_settings_ask_before_another_account_is_shown() {
    let mut w = window();
    let first = w.state().session.mailbox.accounts[0].id;
    let work = work(&mut w);
    type_into(&mut w, "imap.work.example", "s");
    let e = accounts(&mut w, json!({"account": first})).unwrap_err();
    assert!(e.contains("changes that aren't saved"), "{e}");
    assert!(w.state_mut().execute("ui.backstage", json!({"value": false})).is_err(), "closing File would lose them too");
    assert_eq!(in_view(&w).0, Some(work));
    let at = row(&w, first).center();
    testing::click(&mut w, at, egui::PointerButton::Primary, 1);
    w.run_steps(2);
    assert_eq!(in_view(&w).0, Some(work), "asked first");
    w.run_steps(65);
    w.get_by_label("Don't Save").click();
    w.run_steps(3);
    assert_eq!(in_view(&w).0, Some(first));
    assert_eq!(host_of(&w, work), "imap.work.example", "nothing saved");
}

/// Each account's default signatures are on its General tab, and stay there for an account whose
/// signature comes from a file.
#[test]
fn default_signatures_are_on_the_general_tab() {
    let mut w = window();
    let first = w.state().session.mailbox.accounts[0].id;
    w.state_mut().execute("ui.signatureFile", json!({"account": first, "enabled": true})).unwrap();
    accounts(&mut w, json!({})).unwrap();
    for label in [tl!("New messages"), tl!("Replies and forwards")] {
        assert!(!w.get_by_role_and_label(egui::accesskit::Role::ComboBox, label).accesskit_node().is_disabled(), "{label}");
    }
    // The Signatures page points here.
    w.state_mut().execute("ui.backstage", json!({"value": true, "page": "signatures"})).unwrap();
    w.run_steps(3);
    assert!(w.query_by_label("New messages").is_none());
    w.get_by_role_and_label(egui::accesskit::Role::Link, "Accounts").click();
    w.run_steps(3);
    assert_eq!(w.state().ui.backstage_page, "accounts");
}

/// File › Info keeps the mailbox and the data on this computer; the accounts are on File ›
/// Accounts, which Send/Receive › Account Settings opens.
#[test]
fn info_keeps_the_mailbox_and_account_settings_opens_the_page() {
    let mut w = window();
    let first = w.state().session.mailbox.accounts[0].id;
    w.state_mut().execute("ui.backstage", json!({"value": true, "page": "info"})).unwrap();
    w.run_steps(3);
    assert!(w.state().hit.rect("accountsRow", first).is_none());
    assert!(w.query_by_label("Add Account").is_none());
    assert!(w.query_by_label("Remove").is_none());
    let ribbon = crate::ribbon::describe_tab(w.state(), "Send / Receive");
    let item = ribbon.items().find(|item| item.key == "account.settings").expect("Account Settings on the ribbon");
    let (command, params) = item.command.clone().expect("a command");
    w.state_mut().execute(command, params).unwrap();
    w.run_steps(3);
    assert_eq!(w.state().ui.backstage_page, "accounts");
    assert!(w.state().hit.rect("accountsRow", first).is_some());
}

/// Remove asks first: Cancel keeps the account, Remove takes it and the page shows the default
/// account. An account removed while settings typed for it wait (by an agent) takes them along.
#[test]
fn a_removed_account_leaves_the_page_on_another() {
    let mut w = window();
    let first = w.state().session.mailbox.accounts[0].id;
    let other = add(&mut w, json!({"email": "other@example.org"}));
    accounts(&mut w, json!({"account": other})).unwrap();
    w.get_by_label("Remove Account…").click();
    w.run_steps(2);
    assert!(matches!(&w.state().dialog, Some(crate::dialogs::Dialog::Confirm { command, .. }) if command == "account.remove"), "asked first");
    w.get_by_label("Cancel").click();
    w.run_steps(3);
    assert!(w.state().session.mailbox.account(other).is_some(), "Cancel keeps it");
    assert_eq!(in_view(&w).0, Some(other));
    w.get_by_label("Remove Account…").click();
    w.run_steps(2);
    w.get_by_label("Remove").click();
    w.run_steps(3);
    assert!(w.state().session.mailbox.account(other).is_none());
    assert_eq!(in_view(&w).0, Some(first));
    // Settings typed and not saved go with their account.
    let work = work(&mut w);
    type_into(&mut w, "imap.work.example", "s");
    assert!(w.state().accounts_page.unsaved());
    w.state_mut().execute("account.remove", json!({"id": work})).unwrap();
    w.run_steps(3);
    assert!(!w.state().accounts_page.unsaved(), "nothing of it is left to ask about");
    assert_eq!(in_view(&w).0, Some(first));
}

/// With two accounts of the owner's or more, the page says which one is the default; Set as
/// default on another makes it the one new mail is written from.
#[test]
fn set_as_default_makes_the_account_in_view_the_default() {
    let mut w = window();
    let default = |w: &Window| w.state().session.mailbox.default_account_row().map(|row| row.id);
    let one = add(&mut w, json!({"email": "one@example.org", "incoming": {"host": "imap.one.example"}, "outgoing": {"host": "smtp.one.example"}}));
    let two = add(&mut w, json!({"email": "two@example.org", "incoming": {"host": "imap.two.example"}, "outgoing": {"host": "smtp.two.example"}}));
    let was = default(&w);
    assert_ne!(was, Some(two), "fixture: another one is the default");
    accounts(&mut w, json!({"account": two})).unwrap();
    assert!(w.query_by_label("Default account").is_none());
    let at = w.state().hit.rect("accountsDefault", two).expect("Set as default").center();
    testing::click(&mut w, at, egui::PointerButton::Primary, 1);
    w.run_steps(3);
    assert_eq!(default(&w), Some(two));
    assert!(w.query_by_label("Default account").is_some(), "said on it now");
    assert!(w.state().hit.rect("accountsDefault", two).is_none());
    accounts(&mut w, json!({"account": one})).unwrap();
    assert!(w.state().hit.rect("accountsDefault", one).is_some(), "the others can be made the default");
}

/// Save at the foot of the page saves what was typed on Connection, as Account Settings' Save
/// does; the bar is there only while something isn't saved, and nothing is asked after.
#[test]
fn save_on_the_bar_saves_the_connection() {
    let mut w = window();
    let first = w.state().session.mailbox.accounts[0].id;
    let work = work(&mut w);
    assert!(w.state().hit.rect("accountsSave", 0).is_none(), "nothing to save yet");
    type_into(&mut w, "imap.work.example", "s");
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Save").click();
    w.run_steps(4);
    assert!(w.state().hit.rect("accountsSave", 0).is_none(), "saved: the bar goes");
    assert!(host_of(&w, work).ends_with('s'), "{}", host_of(&w, work));
    assert_eq!(accounts(&mut w, json!({"account": first})).unwrap()["account"], first, "nothing left to ask about");
}

/// Save in the question saves, then shows what was chosen; Cancel stays, with what was typed.
#[test]
fn the_questions_save_saves_and_goes_on_and_cancel_stays() {
    let mut w = window();
    let first = w.state().session.mailbox.accounts[0].id;
    let work = work(&mut w);
    type_into(&mut w, "imap.work.example", "s");
    // Another tab asks too; Cancel stays where it was.
    let tab = w.state().hit.rect("accountsTab", 0).expect("General").center();
    testing::click(&mut w, tab, egui::PointerButton::Primary, 1);
    w.run_steps(2);
    answer(&mut w, "unsavedCancel");
    assert_eq!(in_view(&w), (Some(work), Some("connection".into())));
    assert_eq!(host_of(&w, work), "imap.work.example", "nothing saved yet");
    let at = row(&w, first).center();
    testing::click(&mut w, at, egui::PointerButton::Primary, 1);
    w.run_steps(2);
    answer(&mut w, "unsavedSave");
    assert!(host_of(&w, work).ends_with('s'), "{}", host_of(&w, work));
    assert_eq!(in_view(&w).0, Some(first));
}

/// Escape asks first, as Back and the column of File's pages do.
#[test]
fn escape_asks_before_file_closes_over_unsaved_settings() {
    let mut w = window();
    let work = work(&mut w);
    type_into(&mut w, "imap.work.example", "s");
    // (Out of the field first: a click on the account's own row, which changes nothing.)
    let at = row(&w, work).center();
    testing::click(&mut w, at, egui::PointerButton::Primary, 1);
    w.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
    w.step();
    w.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE });
    w.run_steps(3);
    assert!(w.state().ui.backstage, "asked first");
    answer(&mut w, "unsavedDiscard");
    assert!(!w.state().ui.backstage);
    assert_eq!(host_of(&w, work), "imap.work.example");
}

/// File closed by something else (here directly, as a desktop alert's click does) keeps what was
/// typed: File › Accounts shows it again, and an agent can't drop it by choosing another account.
#[test]
fn settings_typed_and_not_saved_wait_while_file_is_closed() {
    let mut w = window();
    let first = w.state().session.mailbox.accounts[0].id;
    let work = work(&mut w);
    type_into(&mut w, "imap.work.example", "s");
    w.state_mut().ui.backstage = false;
    w.run_steps(3);
    assert!(accounts(&mut w, json!({"account": first})).is_err());
    assert!(!w.state().ui.backstage, "refused: File stays closed");
    accounts(&mut w, json!({})).unwrap();
    assert_eq!(in_view(&w).0, Some(work));
    assert!(w.query_all_by_value("imap.work.example").next().is_none(), "what was typed is there");
    let at = row(&w, first).center();
    testing::click(&mut w, at, egui::PointerButton::Primary, 1);
    w.run_steps(2);
    answer(&mut w, "unsavedDiscard");
    assert_eq!(in_view(&w).0, Some(first));
}

/// A Microsoft account whose automatic replies are Off, on their tab, with a host that ends a read
/// at once and keeps each change on its way: whether each job was a change, and the changes'
/// answers to give.
fn replies_on_their_way(w: &mut Window) -> (Id, Jobs, Answers) {
    let microsoft = add(w, json!({"email": "nora@northwind.example", "kind": "microsoft", "auth": "oauth2", "directory": "organisation"}));
    // A host that ends a read at once (it brings nothing) and keeps a change on its way.
    let (jobs, waiting): (Jobs, Answers) = Default::default();
    let (log, held) = (jobs.clone(), waiting.clone());
    w.state_mut().services.graph_auto_replies = Some(Box::new(move |job: crate::auto_replies::AutoRepliesJob| {
        log.lock().unwrap().push(job.change.is_some());
        let (tx, rx) = std::sync::mpsc::channel();
        if job.change.is_some() {
            held.lock().unwrap().push(tx);
        }
        rx
    }));
    w.state_mut().tokens.insert(
        microsoft,
        mailcraft_model::sync::Tokens { access: "a".into(), refresh: "r".into(), expires_at: mailcraft_time::now() + 3_600, ..Default::default() },
    );
    let setting = mailcraft_model::auto_replies::AutoReplies::from_graph(&json!({"status": "disabled"}));
    w.state_mut().stand_in_auto_replies(microsoft, &setting, true).unwrap();
    accounts(w, json!({"account": microsoft, "tab": "automaticReplies"})).unwrap();
    (microsoft, jobs, waiting)
}

type Jobs = std::sync::Arc<std::sync::Mutex<Vec<bool>>>;
type Answers = std::sync::Arc<std::sync::Mutex<Vec<std::sync::mpsc::Sender<crate::auto_replies::AutoRepliesResult>>>>;

/// Save on Automatic Replies sends what was chosen, as the window's OK does; nothing is asked after.
#[test]
fn save_on_automatic_replies_sends_them() {
    let mut w = window();
    let (microsoft, jobs, waiting) = replies_on_their_way(&mut w);
    w.get_by_label("Send automatic replies").click();
    w.run_steps(3);
    assert!(accounts(&mut w, json!({"tab": "general"})).is_err(), "a change not sent yet");
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Save").click();
    w.run_steps(4);
    assert!(jobs.lock().unwrap().contains(&true), "the change went to the server: {:?}", jobs.lock().unwrap());
    // While it is on its way, the form shows what was saved, not what the server had before.
    assert!(!w.state().accounts_page.unsaved());
    let on = w.get_by_label("Send automatic replies").accesskit_node().toggled();
    assert_eq!(on, Some(egui::accesskit::Toggled::True), "kept as saved");
    // Changed again meanwhile: the server's answer doesn't take it away.
    w.get_by_label("Don't send").click();
    w.run_steps(3);
    assert!(w.state().accounts_page.unsaved());
    let answer = crate::auto_replies::AutoRepliesResult {
        account: microsoft,
        setting: Some(mailcraft_model::auto_replies::AutoReplies::from_graph(&json!({"status": "alwaysEnabled"}))),
        changed: true,
        ..Default::default()
    };
    waiting.lock().unwrap().pop().expect("the change, on its way").send(answer).unwrap();
    w.run_steps(4);
    assert!(!w.state().auto_replies_on_way(microsoft), "answered");
    let off = w.get_by_label("Don't send").accesskit_node().toggled();
    assert_eq!(off, Some(egui::accesskit::Toggled::True), "what was chosen after the Save stays");
    assert!(w.state().accounts_page.unsaved(), "and is still asked about");
    // Put back, nothing is left to ask about.
    w.get_by_label("Send automatic replies").click();
    w.run_steps(3);
    assert_eq!(accounts(&mut w, json!({"tab": "general"})).unwrap()["tab"], "general", "nothing left to ask about");
}

/// Automatic Replies as cards: off, only whether they go; on, when and both replies; a range that
/// ends before it starts can't be saved.
#[test]
fn automatic_replies_show_what_goes_when_they_are_on() {
    let mut w = window();
    let microsoft = add(&mut w, json!({"email": "nora@northwind.example", "kind": "microsoft", "auth": "oauth2", "directory": "organisation"}));
    w.state_mut().services.graph_auto_replies = Some(Box::new(|_| std::sync::mpsc::channel().1));
    let setting = mailcraft_model::auto_replies::AutoReplies::from_graph(&json!({"status": "disabled"}));
    w.state_mut().stand_in_auto_replies(microsoft, &setting, true).unwrap();
    accounts(&mut w, json!({"account": microsoft, "tab": "automaticReplies"})).unwrap();
    assert!(w.query_by_label("Don't send").is_some());
    for hidden in ["Only during this time range", "Reply inside my organization", "Reply to people outside my organization"] {
        assert!(w.query_by_label(hidden).is_none(), "{hidden} while they are off");
    }
    w.get_by_label("Send automatic replies").click();
    w.run_steps(3);
    for shown in
        ["Only during this time range", "Reply inside my organization", "Reply to people outside my organization", "Reply outside my organization"]
    {
        assert!(w.query_by_label(shown).is_some(), "{shown} while they are on");
    }
    w.get_by_label("Only during this time range").click();
    w.run_steps(3);
    assert!(w.query_by_label("Starts").is_some() && w.query_by_label("Ends").is_some());
    // A time range that ends when it starts can't be saved.
    let mut form = crate::auto_replies::Draft::open(w.state_mut(), &json!({"account": microsoft})).unwrap();
    (form.on, form.ranged) = (true, true);
    (form.end_date, form.end_time) = (form.start_date.clone(), form.start_time.clone());
    assert!(!form.range_ok() && !form.can_save(w.state()));
}

/// A mailbox with no account of the owner's: General says so, with Add Account.
#[test]
fn an_empty_mailbox_offers_add_account() {
    let mut w = testing::window_on(mailcraft_model::Mailbox::with_local_account("", ""), "view.mail");
    w.state_mut().execute("ui.dismissReminder", json!({"all": true})).unwrap();
    accounts(&mut w, json!({})).unwrap();
    assert!(w.query_by_label("No accounts. Add Account starts one.").is_some());
    // (The list's Add Account is the other.)
    w.query_all_by_role_and_label(egui::accesskit::Role::Button, "Add Account").last().expect("on General").click();
    w.run_steps(3);
    assert_eq!(w.state().dialog.as_ref().map(|d| d.name()), Some("account"));
}

/// Escape with the caret still in the field it typed in: File doesn't close over the change.
#[test]
fn escape_in_a_field_never_closes_file_over_unsaved_settings() {
    let mut w = window();
    work(&mut w);
    type_into(&mut w, "imap.work.example", "s");
    w.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
    w.step();
    w.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE });
    w.run_steps(3);
    assert!(w.state().ui.backstage, "File closed over what was typed");
}

/// A button of the settings that leaves them (Reconnect with Google): the sign-in goes on in the
/// Account Settings window, as from File › Info before.
#[test]
fn reconnect_with_google_goes_on_in_its_window() {
    let mut w = window();
    w.state_mut().services.google_client_id = "synthetic.apps.googleusercontent.com".into();
    w.state_mut().services.google_client_secret = "public-desktop-registration-for-tests".into();
    let google = add(
        &mut w,
        json!({
            "email": "owner@example.org", "auth": "oauth2", "provider": "google",
            "incoming": {"host": "imap.gmail.com", "port": 993, "security": "tls"},
            "outgoing": {"host": "smtp.gmail.com", "port": 465, "security": "tls"}
        }),
    );
    // A sign-in that waits for the owner in the browser.
    type Waiting = std::sync::Arc<std::sync::Mutex<Vec<std::sync::mpsc::Sender<Result<mailcraft_model::sync::Tokens, String>>>>>;
    let waiting: Waiting = Default::default();
    let keep = waiting.clone();
    w.state_mut().services.sign_in = Some(Box::new(move |_| {
        let (tx, rx) = std::sync::mpsc::channel();
        keep.lock().unwrap().push(tx);
        rx
    }));
    accounts(&mut w, json!({"account": google, "tab": "connection"})).unwrap();
    // (Below the fold: scrolled to first.)
    w.get_by_label("Reconnect with Google").scroll_to_me();
    w.run_steps(30);
    w.get_by_label("Reconnect with Google").click();
    w.run_steps(3);
    assert_eq!(w.state().dialog.as_ref().map(|d| d.name()), Some("account"), "the sign-in, in its window");
    assert!(w.state().signing_in());
    assert_eq!(waiting.lock().unwrap().len(), 1);
    // A window as any other: its own Escape gives it up.
    w.key_press(egui::Key::Escape);
    w.run_steps(3);
    assert!(w.state().dialog.is_none(), "Escape closes the window");
    assert!(w.state().ui.backstage, "File stays under it");
}

/// General's settings take effect as they are changed: a name once its field is left, a switch at
/// once; nothing waits for Save.
#[test]
fn general_applies_each_setting_as_it_changes() {
    let mut w = window();
    let work = add(&mut w, json!({"email": "work@example.org", "displayName": "Work Name", "incoming": {"host": "imap.work.example"}}));
    accounts(&mut w, json!({"account": work})).unwrap();
    type_into(&mut w, "Work Name", "s");
    let name = |w: &Window| w.state().session.mailbox.account(work).map(|a| a.display_name.clone()).unwrap_or_default();
    assert_eq!(name(&w), "Work Name", "not while it is typed");
    assert!(w.state().hit.rect("accountsSave", 0).is_none(), "nothing waits for Save");
    w.key_press(egui::Key::Enter);
    w.run_steps(3);
    assert!(name(&w).contains('s') && name(&w) != "Work Name", "{}", name(&w));
    let asks = |w: &Window| w.state().session.mailbox.asks_before_deleting_conversation(work);
    let before = asks(&w);
    w.get_by_role_and_label(egui::accesskit::Role::Switch, "Ask before deleting a conversation").scroll_to_me();
    w.run_steps(30);
    w.get_by_role_and_label(egui::accesskit::Role::Switch, "Ask before deleting a conversation").click();
    w.run_steps(3);
    assert_ne!(asks(&w), before);
    assert!(w.state().hit.rect("accountsSave", 0).is_none());
}

/// An account's own time zone (#1903) is on the General tab, as in Account Settings: ticked, it
/// starts from the zone its mail is shown in now, and the one picked is the account's at once;
/// unticked, it follows File › Options again.
#[test]
fn an_accounts_own_time_zone_is_on_the_general_tab() {
    let mut w = window();
    let work = add(&mut w, json!({"email": "work@example.org", "incoming": {"host": "imap.work.example"}}));
    accounts(&mut w, json!({"account": work})).unwrap();
    let zone = |w: &Window| w.state().session.mailbox.account(work).unwrap().time_zone.clone();
    let own = "A time zone of its own";
    w.get_by_label(own).scroll_to_me();
    w.run_steps(30);
    w.get_by_label(own).click();
    w.run_steps(3);
    assert_eq!(zone(&w), w.state().session.zone().id());
    assert!(!zone(&w).is_empty());
    assert!(w.state().hit.rect("accountsSave", 0).is_none(), "nothing waits for Save");
    w.state_mut().execute("account.edit", json!({"id": work, "timeZone": "America/Halifax"})).unwrap();
    w.run_steps(3);
    let ticked = w.get_by_label(own).accesskit_node().toggled();
    assert_eq!(ticked, Some(egui::accesskit::Toggled::True));
    w.get_by_label(own).click();
    w.run_steps(3);
    assert_eq!(zone(&w), "");
}

/// Cancel at the foot of the page puts back what the account has, and the bar goes.
#[test]
fn cancel_on_the_bar_puts_back_what_was_there() {
    let mut w = window();
    let work = work(&mut w);
    type_into(&mut w, "imap.work.example", "s");
    assert!(w.state().hit.rect("accountsSave", 0).is_some(), "the bar, with something to save");
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel").click();
    w.run_steps(3);
    assert_eq!(host_of(&w, work), "imap.work.example");
    assert!(w.query_all_by_value("imap.work.example").next().is_some(), "the field shows it again");
    assert!(w.state().hit.rect("accountsSave", 0).is_none());
    assert_eq!(in_view(&w), (Some(work), Some("connection".into())));
}

/// Local / Server says what of an account is kept with its server and what only here; a line's
/// button goes where that is set.
#[test]
fn kept_in_step_goes_where_each_thing_is_set() {
    let mut w = window();
    let imap =
        add(&mut w, json!({"email": "ivan@mail.example", "incoming": {"host": "imap.mail.example"}, "outgoing": {"host": "smtp.mail.example"}}));
    accounts(&mut w, json!({"account": imap})).unwrap();
    assert!(w.query_by_role_and_label(egui::accesskit::Role::Label, "The last 12 months kept here in full").is_some(), "its mail, with the server");
    assert!(w.query_by_label("MailCraft doesn't read a calendar from this account").is_some());
    w.get_by_role_and_label(egui::accesskit::Role::Link, "Categories").click();
    w.run_steps(3);
    assert_eq!(in_view(&w), (Some(imap), Some("categories".into())));
}

/// Automatic Replies' band: the permission Save asks for, with Allow…; Ask Again… once Microsoft
/// said no; while Microsoft asks, no button; the organisation's no, nothing to ask.
#[test]
fn automatic_replies_say_what_a_change_waits_for() {
    use crate::auto_replies::Permission;
    let mut w = window();
    let microsoft = add(&mut w, json!({"email": "nora@northwind.example", "kind": "microsoft", "auth": "oauth2", "directory": "organisation"}));
    w.state_mut().services.graph_auto_replies = Some(Box::new(|_| std::sync::mpsc::channel().1));
    let setting = mailcraft_model::auto_replies::AutoReplies::from_graph(&json!({"status": "disabled"}));
    w.state_mut().stand_in_auto_replies(microsoft, &setting, true).unwrap();
    accounts(&mut w, json!({"account": microsoft, "tab": "automaticReplies"})).unwrap();
    let asks = "Saving a change here asks Microsoft for Sync with Outlook. The change goes if it says yes, and is dropped if not.";
    for (perm, text, button) in [
        (Permission::Needed, asks, Some("Allow…")),
        (Permission::Refused("no".into()), asks, Some("Ask Again…")),
        (Permission::Asking, "Microsoft is asking you for Sync with Outlook in your browser. Changes here can be saved once it answers.", None),
        (Permission::Denied, "Your organisation doesn't let MailCraft change your automatic replies. Ask your administrator.", None),
    ] {
        w.state_mut().session.driver.auto_replies.perm.insert(microsoft, perm.clone());
        w.run_steps(3);
        assert!(w.query_by_label(text).is_some(), "{perm:?}");
        for label in ["Allow…", "Ask Again…"] {
            let shown = w.query_by_role_and_label(egui::accesskit::Role::Button, label).is_some();
            assert_eq!(shown, button == Some(label), "{perm:?}: {label}");
        }
    }
    w.state_mut().session.driver.auto_replies.perm.insert(microsoft, Permission::Given);
    w.run_steps(3);
    assert!(w.query_by_label(asks).is_none());
}

/// Escape in the account's name gives up what was typed there, and leaves File open; leaving the
/// field otherwise keeps it.
#[test]
fn escape_in_the_account_name_puts_it_back() {
    let mut w = window();
    let work = work(&mut w);
    accounts(&mut w, json!({"account": work, "tab": "general"})).unwrap();
    let name = |w: &Window| w.state().session.mailbox.account(work).unwrap().name.clone();
    let before = name(&w);
    type_into(&mut w, &before, " (old)");
    w.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
    w.step();
    w.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE });
    w.run_steps(3);
    assert_eq!(name(&w), before, "given up");
    assert!(w.state().ui.backstage, "File stays open");
    type_into(&mut w, &before, " (new)");
    w.event(egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
    w.step();
    w.event(egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE });
    w.run_steps(3);
    assert_eq!(name(&w), format!("{before} (new)"), "kept");
}

/// Closing the window with settings typed and not saved is held once, File › Accounts in view; a
/// second close leaves them. Once they are saved or cancelled, new ones are held again.
#[test]
fn closing_over_unsaved_settings_is_held_once_for_each_change() {
    let mut w = window();
    work(&mut w);
    type_into(&mut w, "imap.work.example", "s");
    w.state_mut().ui.backstage = false;
    assert!(!w.state_mut().close_requested(), "held");
    assert!(w.state().ui.backstage && w.state().ui.backstage_page == "accounts", "the page in view");
    w.run_steps(3);
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel").click();
    w.run_steps(3);
    assert!(!w.state().accounts_page.unsaved());
    // Typed again, after the first was cancelled: held again.
    type_into(&mut w, "imap.work.example", "t");
    assert!(!w.state_mut().close_requested(), "held again for the new change");
    assert!(w.state_mut().close_requested(), "the second close leaves it");
}

/// Changed again while the Save is on its way, and the server turns the Save down: what was typed
/// stays, and is a change against what the server kept.
#[test]
fn a_change_after_a_save_the_server_refused_is_still_a_change() {
    let mut w = window();
    let (microsoft, _, waiting) = replies_on_their_way(&mut w);
    w.get_by_label("Send automatic replies").click();
    w.run_steps(3);
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Save").click();
    w.run_steps(4);
    w.get_by_label("Don't send").click();
    w.run_steps(3);
    let refused = crate::auto_replies::AutoRepliesResult {
        account: microsoft,
        setting: Some(mailcraft_model::auto_replies::AutoReplies::from_graph(&json!({"status": "disabled"}))),
        write_denied: true,
        ..Default::default()
    };
    waiting.lock().unwrap().pop().expect("the change, on its way").send(refused).unwrap();
    w.run_steps(4);
    assert!(!w.state().auto_replies_on_way(microsoft), "answered");
    // "Don't send" is what the server has: nothing to save.
    assert!(!w.state().accounts_page.unsaved(), "the same as the server");
    // "Send automatic replies" again is a change: the server kept them off.
    w.get_by_label("Send automatic replies").click();
    w.run_steps(3);
    assert!(w.state().accounts_page.unsaved(), "a change against what the server kept");
}

/// An account that switches to another kind while its Connection tab is open gets that kind's
/// settings there: the mail servers of an account that now signs in with Microsoft aren't asked for.
#[test]
fn connection_follows_the_account_to_its_new_kind() {
    let mut w = window();
    let work = work(&mut w);
    w.run_steps(3);
    assert!(w.query_all_by_value("imap.work.example").next().is_some(), "its mail server");
    w.state_mut().session.mailbox.account_mut(work).unwrap().kind = mailcraft_model::AccountKind::Microsoft;
    w.run_steps(4);
    assert!(w.query_all_by_value("imap.work.example").next().is_none(), "no IMAP server for an account on Microsoft Graph");
    assert!(!w.state().accounts_page.unsaved());
}

/// Escape in an address the account sends from gives up what was typed there and leaves File
/// open; leaving it otherwise keeps it.
#[test]
fn escape_in_an_address_it_sends_from_puts_it_back() {
    let mut w = window();
    let work = work(&mut w);
    w.state_mut().execute("account.setSenderAddresses", json!({"id": work, "addresses": [{"email": "sales@example.org"}]})).unwrap();
    accounts(&mut w, json!({"account": work, "tab": "general"})).unwrap();
    let first = |w: &Window| w.state().session.mailbox.account(work).unwrap().sender_addresses.first().map(|s| s.email.clone());
    w.query_all_by_value("sales@example.org").find(|n| n.accesskit_node().role() == egui::accesskit::Role::TextInput).unwrap().scroll_to_me();
    w.run_steps(3);
    type_into(&mut w, "sales@example.org", "x");
    w.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
    w.step();
    w.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: false, repeat: false, modifiers: egui::Modifiers::NONE });
    w.run_steps(3);
    assert_eq!(first(&w).as_deref(), Some("sales@example.org"), "given up");
    assert!(w.state().ui.backstage, "File stays open");
}

/// An Exchange server account's Automatic Replies have their tab; while a Save is on its way, the
/// bar says where it goes.
#[test]
fn exchange_automatic_replies_say_they_go_to_its_server() {
    let mut w = window();
    let url = "https://exchange.example.org/EWS/Exchange.asmx";
    let exchange = add(&mut w, json!({"email": "ada@example.org", "kind": "exchange", "ews": {"url": url, "username": "CORP\\ada"}}));
    w.state_mut().passwords.insert(exchange, "pw-1".into());
    // A host that ends a read at once (it brings nothing) and keeps a change on its way.
    let held: Answers = Default::default();
    let keep = held.clone();
    w.state_mut().services.ews_auto_replies = Some(Box::new(move |job: crate::auto_replies::EwsAutoRepliesJob| {
        let (tx, rx) = std::sync::mpsc::channel();
        if job.request.change.is_some() {
            keep.lock().unwrap().push(tx);
        }
        rx
    }));
    let setting = mailcraft_model::auto_replies::AutoReplies::from_graph(&json!({"status": "disabled"}));
    w.state_mut().stand_in_auto_replies(exchange, &setting, true).unwrap();
    let answer = accounts(&mut w, json!({"account": exchange, "tab": "automaticReplies"})).unwrap();
    assert_eq!(answer["tab"], "automaticReplies");
    w.get_by_label("Send automatic replies").click();
    w.run_steps(3);
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Save").click();
    w.run_steps(4);
    // Changed again while that is on its way: the bar says where it is going.
    w.get_by_label("Don't send").click();
    w.run_steps(3);
    assert!(w.query_by_label_contains("Sending to your Exchange server").is_some(), "not to Microsoft 365");
    assert!(w.query_by_label_contains("Sending to Microsoft 365").is_none());
    assert_eq!(held.lock().unwrap().len(), 1, "the change, on its way");
}

/// The outgoing server's own sign-in, under Advanced on Connection: ticked, it waits for Save, and
/// Save keeps it with the account.
#[test]
fn the_outgoing_servers_own_sign_in_is_saved_from_the_page() {
    let mut w = window();
    let work = work(&mut w);
    let tick = "My outgoing server uses different sign-in details";
    w.get_by_label_contains("the outgoing server's sign-in").scroll_to_me();
    w.run_steps(3);
    w.get_by_label_contains("the outgoing server's sign-in").click();
    w.run_steps(3);
    w.get_by_label(tick).scroll_to_me();
    w.run_steps(3);
    w.get_by_label(tick).click();
    w.run_steps(3);
    assert!(w.state().accounts_page.unsaved(), "waits for Save");
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Save").click();
    w.run_steps(4);
    assert!(w.state().session.mailbox.account(work).unwrap().outgoing_own_sign_in, "kept with the account");
    assert!(!w.state().accounts_page.unsaved());
}

/// The hit `kind` of `id`, which is to be on screen.
fn hit(w: &Window, kind: &str, id: u64) -> egui::Rect {
    w.state().hit.rect(kind, id).unwrap_or_else(|| panic!("no {kind} ({id})"))
}

/// An account with servers on its Connection tab, a setting there changed and not saved: the
/// header with Remove Account… and Set as default, the tabs, and the Save bar.
fn changed_settings(w: &mut Window) -> Id {
    let work = work(w);
    type_into(w, "imap.work.example", "x");
    assert!(w.state().accounts_page.unsaved());
    work
}

/// In Hebrew the page is laid out from the right, as the rest of File is: the list on the right of
/// it, the tabs from the right, Remove Account… at the left end of the header, and Save at the left
/// end of its bar with what the bar says on the right. In English, the other way round.
#[test]
fn hebrew_lays_the_page_out_from_the_right() {
    let _language = crate::i18n::RestoreLanguage::hold();
    for language in ["en", "he"] {
        let mut w = window();
        w.state_mut().execute("ui.language", json!({"language": language})).unwrap();
        let work = changed_settings(&mut w);
        let (list, general, connection) = (row(&w, work), hit(&w, "accountsTab", 0), hit(&w, "accountsTab", 1));
        let (remove, save, cancel, said) =
            (hit(&w, "accountsRemove", work), hit(&w, "accountsSave", 0), hit(&w, "accountsCancel", 0), hit(&w, "accountsSaid", 0));
        if language == "he" {
            assert!(list.min.x >= general.max.x, "the list on the right: {list:?} {general:?}");
            assert!(general.min.x >= connection.max.x, "General first from the right");
            assert!(remove.center().x < general.center().x, "Remove Account… at the left end");
            assert!(save.max.x <= cancel.min.x && cancel.max.x <= said.min.x, "Save at the left end: {save:?} {cancel:?} {said:?}");
        } else {
            assert!(list.max.x <= general.min.x, "the list on the left: {list:?} {general:?}");
            assert!(general.max.x <= connection.min.x, "General first from the left");
            assert!(remove.center().x > general.center().x, "Remove Account… at the right end");
            assert!(said.max.x <= cancel.min.x && cancel.max.x <= save.min.x, "Save at the right end: {save:?} {cancel:?} {said:?}");
        }
    }
}

/// Tab goes through the page's fields before it comes to the Save bar at the foot of the page (the
/// bar's room is kept first, the bar itself drawn after the page).
#[test]
fn tab_comes_to_save_after_the_pages_fields() {
    let mut w = window();
    changed_settings(&mut w);
    let start = hit(&w, "accountsTab", 0).min.x;
    let mut reached = "";
    for _ in 0..80 {
        w.key_press(egui::Key::Tab);
        w.run_steps(2);
        let Some(at) = w.ctx.memory(|m| m.focused()).and_then(|id| w.ctx.read_response(id)).map(|r| r.rect) else { continue };
        if [hit(&w, "accountsSave", 0), hit(&w, "accountsCancel", 0)].contains(&at) {
            reached = "the bar";
            break;
        }
        if at.center().x < start {
            reached = "the column of pages or the list";
            break;
        }
    }
    assert_eq!(reached, "the bar", "after the last field of the page");
}

/// Enter in one of Automatic Replies' dates saves them, as OK in their window does; Enter with
/// nothing in focus, Enter while a date isn't one, and the repeats of an Enter held down save
/// nothing.
#[test]
fn enter_in_a_date_of_automatic_replies_saves_them() {
    let mut w = window();
    let (_, jobs, _) = replies_on_their_way(&mut w);
    w.get_by_label("Send automatic replies").click();
    w.run_steps(3);
    w.get_by_label("Only during this time range").click();
    w.run_steps(3);
    w.key_press(egui::Key::Enter);
    w.run_steps(3);
    assert!(w.state().accounts_page.unsaved() && !jobs.lock().unwrap().contains(&true), "nothing in focus: nothing saved");
    let is_date = |v: &str| v.len() == 10 && crate::dates::parse_numeric(v).is_some();
    let dates: Vec<String> =
        w.query_all_by_role(egui::accesskit::Role::TextInput).filter_map(|n| n.accesskit_node().value()).filter(|v| is_date(v)).collect();
    assert_eq!(dates.len(), 2, "the start's and the end's: {dates:?}");
    let saved = || jobs.lock().unwrap().contains(&true);
    // What the field showing `now` holds, written over with `text`.
    let retype = |w: &mut Window, now: &str, text: &str| {
        type_into(w, now, "");
        for _ in 0..12 {
            w.key_press(egui::Key::Backspace);
        }
        w.event(egui::Event::Text(text.into()));
        w.run_steps(3);
    };
    // The end's date as something that isn't one.
    retype(&mut w, &dates[1], "x");
    w.key_press(egui::Key::Enter);
    w.run_steps(3);
    assert!(!saved(), "a date that isn't one: nothing saved");
    // The date again, and an Enter that went down with nothing in focus held down while the date
    // gets the keyboard.
    retype(&mut w, "x", &dates[1]);
    w.ctx.memory_mut(|m| m.stop_text_input());
    w.run_steps(2);
    let enter = |pressed, repeat| egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed, repeat, modifiers: Default::default() };
    w.event(enter(true, false));
    w.run_steps(2);
    type_into(&mut w, &dates[1], "");
    for _ in 0..3 {
        w.event(enter(true, true));
        w.run_steps(2);
    }
    assert!(!saved(), "an Enter held down: its repeats save nothing");
    w.event(enter(false, false));
    w.run_steps(2);
    type_into(&mut w, &dates[1], "");
    w.key_press(egui::Key::Enter);
    w.run_steps(4);
    assert!(jobs.lock().unwrap().contains(&true), "the change went to the server: {:?}", jobs.lock().unwrap());
    assert!(!w.state().accounts_page.unsaved());
}

/// In a narrow window, Edit Order beside the drop-down puts the list with its arrows in the page's
/// place; an arrow moves the account, and Done brings the page back.
#[test]
fn a_narrow_window_puts_the_accounts_in_another_order_too() {
    let mut w = window();
    add(&mut w, json!({"email": "work@example.org", "incoming": {"host": "imap.work.example"}, "outgoing": {"host": "smtp.work.example"}}));
    accounts(&mut w, json!({})).unwrap();
    w.set_size(egui::vec2(760.0, 800.0));
    w.run_steps(3);
    let before = owners(&w);
    assert!(w.state().hit.rect("accountsRow", before[0]).is_none(), "the drop-down, not the list");
    let order = hit(&w, "accountsOrder", 0);
    testing::click(&mut w, order.center(), egui::PointerButton::Primary, 1);
    w.run_steps(3);
    assert!(w.state().hit.rect("accountsTab", 0).is_none(), "the list in the page's place");
    let second = w.state().session.mailbox.account_row(before[1]).unwrap().name_or_address().to_string();
    w.get_by_label(&format!("Move Up: {second}")).click();
    w.run_steps(3);
    assert_eq!(owners(&w)[0], before[1], "moved up");
    let done = hit(&w, "accountsOrder", 0);
    testing::click(&mut w, done.center(), egui::PointerButton::Primary, 1);
    w.run_steps(3);
    assert!(w.state().hit.rect("accountsTab", 0).is_some(), "the page again");
}

/// What the page keeps while it is used (an address being typed under Other addresses you send
/// from, a question waiting for an answer) is the mailbox's: once another mailbox is opened, its
/// account with the same id has neither.
#[test]
fn what_was_typed_for_an_account_stays_with_its_mailbox() {
    let mut w = window();
    let work = work(&mut w);
    w.state_mut().execute("account.setSenderAddresses", json!({"id": work, "addresses": [{"email": "sales@example.org"}]})).unwrap();
    accounts(&mut w, json!({"account": work, "tab": "general"})).unwrap();
    let typed = crate::accounts_page::key(w.state(), ("accounts_alias_new", work, true));
    w.ctx.data_mut(|d| d.insert_temp(typed, "typed@example.org".to_string()));
    w.query_all_by_value("sales@example.org").find(|n| n.accesskit_node().role() == egui::accesskit::Role::TextInput).unwrap().scroll_to_me();
    w.run_steps(3);
    let cross = hit(&w, "accountsAliasRemove", 0);
    testing::click(&mut w, cross.center(), egui::PointerButton::Primary, 1);
    w.run_steps(3);
    assert!(w.state().hit.rect("accountsQuestionGo", 0).is_some(), "Remove sales@example.org? is asked");
    assert!(w.query_all_by_value("typed@example.org").next().is_some(), "and the address being typed is there");
    // Another mailbox, whose account has the same id and the same address it sends from.
    let copy = w.state().session.mailbox.clone();
    w.state_mut().session.replace_mailbox(copy, None);
    w.run_steps(3);
    accounts(&mut w, json!({"account": work, "tab": "general"})).unwrap();
    assert!(w.state().hit.rect("accountsQuestionGo", 0).is_none(), "the question was the other mailbox's");
    assert!(w.query_all_by_value("typed@example.org").next().is_none(), "and so was the address being typed");
}

/// The page's buttons fit in every language in the narrowest window MailCraft opens (760 points
/// wide): Remove Account… and Set as default beside the account's name, each on one line and clear
/// of the other and of its picture; Save and Cancel beside what the bar says.
#[test]
fn the_pages_buttons_fit_in_every_language() {
    let _language = crate::i18n::RestoreLanguage::hold();
    for language in crate::i18n::Lang::ALL {
        let mut w = window();
        w.set_size(egui::vec2(760.0, 600.0));
        w.state_mut().execute("ui.language", json!({"language": language.code()})).unwrap();
        let work = changed_settings(&mut w);
        let code = language.code();
        let (remove, default, general) = (hit(&w, "accountsRemove", work), hit(&w, "accountsDefault", work), hit(&w, "accountsTab", 0));
        let (save, cancel, said) = (hit(&w, "accountsSave", 0), hit(&w, "accountsCancel", 0), hit(&w, "accountsSaid", 0));
        let screen = w.ctx.content_rect();
        for (name, r) in [("Remove Account…", remove), ("Set as default", default), ("Save", save), ("Cancel", cancel)] {
            assert!(r.height() < 40.0, "{code}: {name} on one line: {r:?}");
            assert!(screen.contains_rect(r), "{code}: {name} on screen: {r:?}");
        }
        assert!(!remove.intersects(default), "{code}: Remove Account… {remove:?} over Set as default {default:?}");
        // (The account's picture, 46 points, and the gap after it, at the start of the header.)
        let clear = if language.is_rtl() {
            remove.max.x.max(default.max.x) <= general.max.x - 52.0
        } else {
            remove.min.x.min(default.min.x) >= general.min.x + 52.0
        };
        assert!(clear, "{code}: the buttons reach the picture: {remove:?} {default:?} from {general:?}");
        assert!(!said.intersects(cancel) && !said.intersects(save) && !save.intersects(cancel), "{code}: {said:?} {cancel:?} {save:?}");
    }
}

/// Sign In Again on Connection opens Microsoft's page for what the account's mail goes through: an
/// account on Microsoft Graph, for its mail there too; one that still reads its mail over IMAP,
/// for its calendar, contacts and sending, as File › Info's Connect calendar and contacts did,
/// and never for reading or changing its mail through Graph.
#[test]
fn sign_in_again_asks_for_what_the_accounts_mail_goes_through() {
    let mut w = window();
    let asked: std::sync::Arc<std::sync::Mutex<Vec<(Id, bool, bool)>>> = Default::default();
    let log = asked.clone();
    w.state_mut().services.sign_in = Some(Box::new(move |req: crate::SignInRequest| {
        log.lock().unwrap().push((req.account, req.graph, req.mail_write));
        std::sync::mpsc::channel().1
    }));
    let imap = add(
        &mut w,
        json!({"email": "ada@contoso.example", "auth": "oauth2", "incoming": {"host": "outlook.office365.com"}, "outgoing": {"host": "smtp.office365.com"}}),
    );
    let graph = add(&mut w, json!({"email": "nora@northwind.example", "kind": "microsoft", "auth": "oauth2", "directory": "organisation"}));
    for (id, mail_write) in [(imap, false), (graph, true)] {
        accounts(&mut w, json!({"account": id, "tab": "connection"})).unwrap();
        let button = hit(&w, "accountsSignInAgain", id);
        testing::click(&mut w, button.center(), egui::PointerButton::Primary, 1);
        w.run_steps(3);
        assert_eq!(asked.lock().unwrap().last().copied(), Some((id, true, mail_write)), "{id}");
        // (The stand-in page brings nothing back: the sign-in is over by now.)
        w.run_steps(2);
        assert!(!w.state().signing_in());
    }
}

/// An IMAP account's Skip uploading sent copies (#2326) is on its Connection tab under its
/// servers, and waits for Save as they do.
#[test]
fn skipping_the_sent_copy_is_set_beside_the_servers() {
    let mut w = window();
    let work = work(&mut w);
    let label = "Skip uploading sent copies";
    w.get_by_role_and_label(egui::accesskit::Role::Switch, label).scroll_to_me();
    w.run_steps(3);
    w.get_by_role_and_label(egui::accesskit::Role::Switch, label).click();
    w.run_steps(3);
    assert!(w.state().accounts_page.unsaved(), "waits for Save");
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Save").click();
    w.run_steps(4);
    assert!(w.state().session.mailbox.account(work).unwrap().skip_sent_append, "kept with the account");
    assert!(!w.state().accounts_page.unsaved());
}

/// An account that signs in with its own identity provider (#1831) has that provider's settings
/// under its Connection tab's Advanced, as Account Settings had them; a client secret typed there
/// is a change that waits for Save, and Save keeps it where secrets are kept. A redirect port typed
/// that can't be one waits for Save too, which says why it can't keep it.
#[test]
fn an_own_identity_providers_settings_are_on_the_connection_tab() {
    const ISSUER: &str = "https://id.example.org/realms/mail";
    let mut w = window();
    let id = add(
        &mut w,
        json!({"email": "alice@example.org", "incoming": {"host": "mail.example.org"}, "outgoing": {"host": "mail.example.org"}, "auth": "oauth2", "provider": "custom", "clientId": "mailcraft", "issuer": ISSUER, "authorizeUrl": format!("{ISSUER}/auth"), "tokenUrl": format!("{ISSUER}/token")}),
    );
    accounts(&mut w, json!({"account": id, "tab": "connection"})).unwrap();
    assert!(w.query_by_label("Your own identity provider").is_some(), "how it signs in, in its Sign-in card");
    w.get_by_label_contains("app registration").click();
    w.run_steps(3);
    w.get_by_label("Identity provider (issuer)").scroll_to_me();
    w.run_steps(3);
    assert!(w.query_all_by_value(ISSUER).next().is_some(), "its identity provider, to change");
    assert!(w.query_by_label_contains("The sign-in is only sent to: mail.example.org").is_some());
    assert!(!w.state().accounts_page.unsaved(), "nothing changed yet");
    let secret = w.query_all_by_role(egui::accesskit::Role::PasswordInput).last().expect("the client secret");
    secret.focus();
    w.run_steps(2);
    w.event(egui::Event::Text("s3cr3t-example".into()));
    w.run_steps(3);
    assert!(w.state().accounts_page.unsaved(), "a typed client secret waits for Save");
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Save").click();
    w.run_steps(4);
    assert_eq!(w.state().client_secret_of(id), "s3cr3t-example");
    assert!(w.state().session.mailbox.account(id).unwrap().oauth.as_ref().is_some_and(|o| o.has_secret));
    assert!(!w.state().accounts_page.unsaved());
    // A redirect port that can't be one is a change too, which Save says it can't keep.
    w.get_by_label_contains("app registration").scroll_to_me();
    w.run_steps(3);
    if w.query_by_label("Identity provider (issuer)").is_none() {
        w.get_by_label_contains("app registration").click();
        w.run_steps(3);
    }
    // (The field under its caption.)
    let below = w.get_by_label("Redirect port").rect().bottom();
    let port = w
        .query_all_by_role(egui::accesskit::Role::TextInput)
        .filter(|n| n.rect().top() >= below)
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("the redirect port");
    port.focus();
    w.run_steps(2);
    w.event(egui::Event::Text("99999".into()));
    w.run_steps(3);
    assert!(w.state().accounts_page.unsaved(), "a port that can't be one waits for Save");
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Save").click();
    w.run_steps(4);
    assert!(w.query_by_label_contains("The redirect port is a number from 1 to 65535").is_some());
    assert_eq!(w.state().session.mailbox.account(id).unwrap().oauth.as_ref().map(|o| o.redirect_port), Some(None));
}

/// An account linked from GNOME Online Accounts keeps its servers in GNOME, but whether its server
/// keeps the copy of what is sent is still set on its Connection tab, as Account Settings set it.
#[test]
fn a_linked_accounts_sent_copies_are_set_on_its_connection_tab() {
    let mut w = window();
    let id = add(
        &mut w,
        json!({"email": "owner@example.org", "kind": "imap", "username": "owner", "incoming": {"host": "imap.example.org", "port": 993, "security": "tls"}, "outgoing": {"host": "smtp.example.org", "port": 465, "security": "tls"}, "goa": {"id": "one", "provider": "imap_smtp"}}),
    );
    accounts(&mut w, json!({"account": id, "tab": "connection"})).unwrap();
    let label = "Skip uploading sent copies";
    w.get_by_role_and_label(egui::accesskit::Role::Switch, label).scroll_to_me();
    w.run_steps(3);
    w.get_by_role_and_label(egui::accesskit::Role::Switch, label).click();
    w.run_steps(3);
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Save").click();
    w.run_steps(4);
    assert!(w.state().session.mailbox.account(id).unwrap().skip_sent_append, "kept with the account");
}

/// A sign-in built in for Microsoft or Google shows, under Advanced, the values it goes by
/// (#1831), beside the client ID that can change.
#[test]
fn a_built_in_sign_in_shows_the_values_it_goes_by() {
    let mut w = window();
    let id =
        add(&mut w, json!({"email": "ada@lumen.example", "auth": "oauth2", "provider": "microsoft", "incoming": {"host": "outlook.office365.com"}}));
    accounts(&mut w, json!({"account": id, "tab": "connection"})).unwrap();
    w.get_by_label_contains("app registration").click();
    w.run_steps(3);
    w.get_by_label("Identity provider").scroll_to_me();
    w.run_steps(3);
    assert!(w.query_by_label("Microsoft 365 or Outlook.com (built in)").is_some());
    for shown in ["Sign-in address", "Token address", "Scopes", "Mechanism", "Application (client) ID"] {
        assert!(w.query_by_label(shown).is_some(), "{shown}");
    }
}

/// An account on Microsoft Graph asks for Graph's permissions and signs in to no mail server: its
/// Connection tab shows where it signs in, and no IMAP scopes or mechanism it doesn't use.
#[test]
fn a_graph_account_shows_no_mail_server_sign_in_values() {
    let mut w = window();
    let id = add(&mut w, json!({"email": "nora@northwind.example", "kind": "microsoft", "auth": "oauth2", "provider": "microsoft"}));
    accounts(&mut w, json!({"account": id, "tab": "connection"})).unwrap();
    w.get_by_label_contains("app registration").click();
    w.run_steps(3);
    w.get_by_label("Token address").scroll_to_me();
    w.run_steps(3);
    assert!(w.query_by_label("Sign-in address").is_some());
    assert!(w.query_by_label("Scopes").is_none() && w.query_by_label("Mechanism").is_none());
}

/// An IMAP account keeps a window of its mail here (#653), but nothing of it downloads in full in
/// the background: General has Mail to keep offline and not Download messages in full.
#[test]
fn an_imap_account_has_no_download_in_full() {
    let mut w = window();
    let imap =
        add(&mut w, json!({"email": "ivan@mail.example", "incoming": {"host": "imap.mail.example"}, "outgoing": {"host": "smtp.mail.example"}}));
    accounts(&mut w, json!({"account": imap})).unwrap();
    w.get_by_label("Mail to keep offline").scroll_to_me();
    w.run_steps(3);
    assert!(w.query_by_label("Download messages in full").is_none());
}

/// The page's settings going (File closing) leave alone a client secret typed in Add Account,
/// which may be waiting on the browser with it: that one is the new account's.
#[test]
fn a_new_accounts_client_secret_outlasts_the_pages_settings() {
    let mut w = window();
    work(&mut w);
    w.state_mut().client_secrets.insert(0, ("for the new account".into(), "s3cr3t-example".into()));
    w.state_mut().execute("ui.backstage", json!({"value": false})).unwrap();
    w.run_steps(3);
    assert!(w.state().client_secrets.contains_key(&0));
}

/// An account a command turns into one with its own identity provider (`asCustom`) is shown with
/// its new settings: the form made for its Microsoft sign-in goes.
#[test]
fn an_account_turned_to_its_own_identity_provider_shows_its_new_settings() {
    let mut w = window();
    let id = add(
        &mut w,
        json!({"email": "ada@mail.example.org", "auth": "oauth2", "provider": "microsoft", "incoming": {"host": "mail.example.org", "port": 993}, "outgoing": {"host": "mail.example.org", "port": 465}}),
    );
    accounts(&mut w, json!({"account": id, "tab": "connection"})).unwrap();
    assert!(w.query_by_label("Your own identity provider").is_none());
    let edit = json!({"id": id, "asCustom": true, "clientId": "mine", "issuer": "https://id.example.org", "authorizeUrl": "https://id.example.org/authorize", "tokenUrl": "https://id.example.org/token"});
    w.state_mut().execute("account.edit", edit).unwrap();
    w.run_steps(4);
    assert!(w.query_by_label("Your own identity provider").is_some(), "how it signs in now");
    // So is one that signed in with a password and now signs in with Google.
    let google = add(
        &mut w,
        json!({"email": "ada@gmail.example", "incoming": {"host": "imap.gmail.com"}, "outgoing": {"host": "smtp.gmail.com"}, "auth": "oauth2", "provider": "google"}),
    );
    let password =
        add(&mut w, json!({"email": "ivan@mail.example", "incoming": {"host": "imap.mail.example"}, "outgoing": {"host": "smtp.mail.example"}}));
    accounts(&mut w, json!({"account": password, "tab": "connection"})).unwrap();
    assert!(w.query_by_label_contains("app registration").is_none());
    let oauth = w.state().session.mailbox.account(google).unwrap().oauth.clone();
    w.state_mut().session.mailbox.account_mut(password).unwrap().oauth = oauth;
    w.run_steps(4);
    assert!(w.query_by_label_contains("app registration").is_some(), "its Google sign-in's settings");
}

/// While the calendar and contacts servers' preview is on, the Connection tab offers one, and says
/// whether the contacts of one are read for the account: an ordinary IMAP account's and a Gmail
/// one's are; one of Microsoft's, an Exchange server's or a JMAP account's keeps its own calendars
/// and contacts, and only other calendars come from there. Switched off, nothing is offered.
#[test]
fn the_calendar_server_card_says_what_is_read_there() {
    let mut w = window();
    let work = work(&mut w);
    w.state_mut().session.switch_dav(None);
    let plain = w.state().session.mailbox.account(work).unwrap().clone();
    let microsoft = |a: &mut mailcraft_model::Account| {
        a.oauth = Some(mailcraft_model::OAuth { provider: mailcraft_model::OAuthProvider::Microsoft, ..Default::default() })
    };
    let changes: [(&str, &str, fn(&mut mailcraft_model::Account)); 5] = [
        ("an ordinary one", "Calendars and contacts: not set up", |_| {}),
        ("Gmail with an app password", "Calendars and contacts from another server: not set up", |a| {
            a.incoming.as_mut().unwrap().host = "imap.gmail.com".into()
        }),
        ("Microsoft's", "Calendars from another server: not set up", microsoft),
        ("an Exchange server", "Calendars from another server: not set up", |a| {
            a.kind = mailcraft_model::AccountKind::Exchange;
            a.ews = Some(mailcraft_model::EwsServer { url: "https://mail.work.example/EWS/Exchange.asmx".into(), ..Default::default() });
        }),
        ("a JMAP account", "Calendars from another server: not set up", |a| {
            a.kind = mailcraft_model::AccountKind::Jmap;
            a.jmap = Some(mailcraft_model::JmapServer { session: "https://jmap.work.example/.well-known/jmap".into(), ..Default::default() });
        }),
    ];
    for (which, line, change) in changes {
        let mut account = plain.clone();
        change(&mut account);
        *w.state_mut().session.mailbox.account_mut(work).unwrap() = account;
        w.run_steps(4);
        w.get_by_label(line).scroll_to_me();
        w.run_steps(2);
        assert!(w.query_by_label("Set Up…").is_some(), "{which}");
    }
    *w.state_mut().session.mailbox.account_mut(work).unwrap() = plain;
    w.state_mut().session.switch_dav(Some("0"));
    w.run_steps(4);
    assert!(w.query_by_label("Calendar and contacts server").is_none());
}

/// The question names both servers when calendars and contacts are on two, and not a contacts server
/// that is never read (a JMAP account's).
#[test]
fn stopping_names_only_the_servers_that_are_read() {
    let mut w = window();
    let work = work(&mut w);
    w.state_mut().session.switch_dav(None);
    let homes = json!({"id": work, "calendarHomes": ["https://cal.a.example/ada/"], "contactHomes": ["https://cards.b.example/ada/"]});
    w.state_mut().execute("account.davSet", homes).unwrap();
    for (jmap, title) in [(false, "Stop using cal.a.example, cards.b.example?"), (true, "Stop using cal.a.example?")] {
        if jmap {
            let account = w.state_mut().session.mailbox.account_mut(work).unwrap();
            account.kind = mailcraft_model::AccountKind::Jmap;
            account.jmap = Some(mailcraft_model::JmapServer { session: "https://jmap.c.example/.well-known/jmap".into(), ..Default::default() });
        }
        accounts(&mut w, json!({"account": work, "tab": "connection"})).unwrap();
        w.run_steps(4);
        w.get_by_label("Stop Using…").scroll_to_me();
        w.run_steps(2);
        w.get_by_label("Stop Using…").click();
        w.run_steps(3);
        assert!(w.query_all_by_label(title).next().is_some(), "{title}");
        w.event(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE });
        w.run_steps(3);
    }
}

/// With changes still waiting for it, stopping a calendar server asks once, and about them: nothing
/// is stopped until the owner says so.
#[test]
fn stopping_a_calendar_server_asks_about_what_still_waits() {
    let mut w = window();
    let work = work(&mut w);
    let home = "https://dav.work.example/ada/";
    w.state_mut().session.switch_dav(None);
    w.state_mut().execute("account.davSet", json!({"id": work, "calendarHomes": [home]})).unwrap();
    let mailbox = &mut w.state_mut().session.mailbox;
    let state = mailcraft_model::DavCollectionState { href: format!("{home}work/"), ..Default::default() };
    mailbox.account_mut(work).unwrap().dav.as_mut().unwrap().collections.push(state);
    mailbox.event_changes.push(mailcraft_model::remote::EventChange {
        account: work,
        kind: mailcraft_model::remote::EventChangeKind::Delete,
        remote: format!("{home}work/1.ics"),
        base: Some(Box::new(mailcraft_model::Event { title: "Budget".into(), ..Default::default() })),
        ..Default::default()
    });
    accounts(&mut w, json!({"account": work, "tab": "connection"})).unwrap();
    w.run_steps(4);
    w.get_by_label("Stop Using…").scroll_to_me();
    w.run_steps(2);
    w.get_by_label("Stop Using…").click();
    w.run_steps(3);
    assert!(w.state().hit.rect("accountsQuestionGo", 0).is_none(), "one question, not two");
    let Some(crate::dialogs::Dialog::Confirm { command, .. }) = &w.state().dialog else { panic!("it asks") };
    assert_eq!(command, "account.davOff");
    assert!(w.state().session.mailbox.account(work).unwrap().dav.is_some(), "only asked");
    // (It answers once the question could be read.)
    w.run_steps(65);
    w.get_by_label("Stop Without Sending").click();
    w.run_steps(3);
    assert!(w.state().session.mailbox.account(work).unwrap().dav.is_none());
}

/// Whether changes go to an account's calendar server (#209) is what its General tab and its
/// Connection tab say: only read until the owner says so.
#[test]
fn what_is_sent_to_a_calendar_server_is_said_on_both_tabs() {
    let mut w = window();
    let work = work(&mut w);
    w.state_mut().session.switch_dav(None);
    w.state_mut().execute("account.davSet", json!({"id": work, "calendarHomes": ["https://dav.work.example/ada/"]})).unwrap();
    for (yes, general, connection) in [
        (false, "Only read here: whether your changes are sent is in Change… on the Connection tab", "Nothing is sent to the server"),
        (true, "", "Your changes are sent to the server."),
    ] {
        mailcraft_engine::cmd::dav_account::answer_sending(&mut w.state_mut().session, work, Some(yes), None).unwrap();
        let row = w.state().session.mailbox.account_row(work).unwrap();
        let line = crate::accounts_page::kept::lines(w.state(), &row)
            .into_iter()
            .find(|line| line.what == crate::accounts_page::kept::What::Calendar)
            .unwrap();
        assert_eq!(line.detail, general, "{yes}");
        accounts(&mut w, json!({"account": work, "tab": "connection"})).unwrap();
        w.run_steps(4);
        w.get_by_label("Stop Using…").scroll_to_me();
        w.run_steps(2);
        assert!(w.query_by_label_contains(connection).is_some(), "{connection}");
    }
}

/// The calendar server's row says it signs in as mail does only when it is so: never for an account
/// whose mail secret doesn't go there, such as one that signs in with Microsoft.
#[test]
fn a_calendar_server_signs_in_as_mail_only_with_the_mail_password() {
    let mut w = window();
    let work = work(&mut w);
    w.state_mut().session.switch_dav(None);
    w.state_mut().execute("account.davSet", json!({"id": work, "calendarHomes": ["https://dav.work.example/work/"]})).unwrap();
    w.run_steps(4);
    let same = "The same user name and password as for mail.";
    w.get_by_label("Stop Using…").scroll_to_me();
    w.run_steps(2);
    assert!(w.query_by_label_contains(same).is_some(), "a password's account");
    w.state_mut().session.mailbox.account_mut(work).unwrap().oauth =
        Some(mailcraft_model::OAuth { provider: mailcraft_model::OAuthProvider::Microsoft, ..Default::default() });
    w.run_steps(4);
    w.get_by_label("Stop Using…").scroll_to_me();
    w.run_steps(2);
    assert!(w.query_by_label_contains(same).is_none(), "its Microsoft sign-in's token never goes there");
}

/// Switched off, an account's calendar and contacts server stays on its Connection tab with the way
/// to stop using it, and nothing to change it with; switched on, it can be changed. Stopping asks
/// first, and says that it can't be undone.
#[test]
fn switched_off_a_calendar_server_can_still_be_stopped() {
    let mut w = window();
    let work = work(&mut w);
    w.state_mut().session.switch_dav(None);
    w.state_mut().execute("account.davSet", json!({"id": work, "calendarHomes": ["https://dav.work.example/ada/"]})).unwrap();
    w.run_steps(4);
    w.get_by_label("Stop Using…").scroll_to_me();
    w.run_steps(2);
    assert!(w.query_by_label("Change…").is_some(), "switched on");
    w.state_mut().session.switch_dav(Some("0"));
    w.run_steps(4);
    assert!(w.query_by_label("Change…").is_none(), "switched off");
    w.get_by_label("Stop Using…").click();
    w.run_steps(3);
    assert!(w.query_by_label("This can't be undone, and nor can anything done before it.").is_some());
    assert!(w.state().session.mailbox.account(work).unwrap().dav.is_some(), "only asked");
    let go = hit(&w, "accountsQuestionGo", 0).center();
    testing::click(&mut w, go, egui::PointerButton::Primary, 1);
    w.run_steps(3);
    assert!(w.state().session.mailbox.account(work).unwrap().dav.is_none());
}

/// An account that signs in with Microsoft has, on its General tab, whether to be asked to keep it
/// in step with Outlook when its sign-in lacks a permission (#1129); an account without that sign-in
/// hasn't.
#[test]
fn whether_to_ask_to_keep_in_step_is_on_the_general_tab() {
    let mut w = window();
    let label = "Ask to keep tasks, rules and settings in step with Outlook";
    let work = work(&mut w);
    accounts(&mut w, json!({"account": work, "tab": "general"})).unwrap();
    assert!(w.query_by_label(label).is_none(), "a password's account");
    let microsoft = add(&mut w, json!({"email": "nora@northwind.example", "kind": "microsoft", "auth": "oauth2", "directory": "organisation"}));
    accounts(&mut w, json!({"account": microsoft, "tab": "general"})).unwrap();
    w.get_by_role_and_label(egui::accesskit::Role::Switch, label).scroll_to_me();
    w.run_steps(30);
    assert!(!w.state().session.mailbox.account(microsoft).unwrap().skip_sync_question);
    w.get_by_role_and_label(egui::accesskit::Role::Switch, label).click();
    w.run_steps(3);
    assert!(w.state().session.mailbox.account(microsoft).unwrap().skip_sync_question, "at once");
    // A no to the question kept the parts waiting; turned back on, they are asked about again.
    w.state_mut().sync_declined.insert(microsoft);
    w.state_mut().session.driver.tasks.perm.insert(microsoft, crate::task_sync::Permission::Declined);
    w.get_by_role_and_label(egui::accesskit::Role::Switch, label).click();
    w.run_steps(3);
    assert!(!w.state().session.mailbox.account(microsoft).unwrap().skip_sync_question);
    assert!(!w.state().sync_declined.contains(&microsoft), "the question comes again");
    assert_eq!(w.state().session.driver.tasks.perm.get(&microsoft), Some(&crate::task_sync::Permission::Needed));
}

/// An IMAP account's other addresses are in two cards by kind (#1313): one added in Addresses you
/// may send as is sent as, never the owner's own, and the aliases stay aliases; ↑ makes one an alias.
#[test]
fn an_address_sent_as_is_added_in_its_own_card() {
    let mut w = window();
    let work = work(&mut w);
    let addresses = json!([{"email": "me@work.example"}, {"email": "team@work.example", "kind": "sendAs"}]);
    w.state_mut().execute("account.setSenderAddresses", json!({"id": work, "addresses": addresses})).unwrap();
    accounts(&mut w, json!({"account": work, "tab": "general"})).unwrap();
    w.get_by_label("Addresses you may send as").scroll_to_me();
    w.run_steps(3);
    let add = hit(&w, "accountsSendAsAdd", work);
    let field = w
        .query_all_by_role(egui::accesskit::Role::TextInput)
        .filter(|n| n.rect().right() <= add.left() + 1.0)
        .min_by(|a, b| (a.rect().center().y - add.center().y).abs().total_cmp(&(b.rect().center().y - add.center().y).abs()))
        .expect("the card's address field");
    field.focus();
    w.run_steps(2);
    w.event(egui::Event::Text("list@work.example".into()));
    w.run_steps(2);
    testing::click(&mut w, add.center(), egui::PointerButton::Primary, 1);
    w.run_steps(3);
    let kinds: Vec<(String, mailcraft_model::SenderKind)> =
        w.state().session.mailbox.account(work).unwrap().sender_addresses.iter().map(|s| (s.email.clone(), s.kind)).collect();
    use mailcraft_model::SenderKind::{Alias, SendAs};
    assert_eq!(kinds, [("me@work.example".to_string(), Alias), ("team@work.example".to_string(), SendAs), ("list@work.example".to_string(), SendAs)]);
    // ↑ on one sent as makes it an alias.
    let up = hit(&w, "accountsAliasMove", 1).center();
    testing::click(&mut w, up, egui::PointerButton::Primary, 1);
    w.run_steps(3);
    assert_eq!(w.state().session.mailbox.account(work).unwrap().sender_addresses[1].kind, Alias);
}

/// A click whose press and release come in one pass, as from a slow window or a touchpad.
fn quick_click(w: &mut Window, at: Pos2) {
    w.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        w.event(egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
    }
    w.run_steps(4);
}

fn shift_tab(w: &mut Window) {
    for pressed in [true, false] {
        w.event(egui::Event::Key { key: egui::Key::Tab, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::SHIFT });
    }
    w.run_steps(4);
}

fn named_account(w: &mut Window) -> Id {
    let work = add(w, json!({"email": "work@example.org", "displayName": "Work Name", "incoming": {"host": "imap.work.example"}}));
    accounts(w, json!({"account": work})).unwrap();
    work
}

/// A name still being typed is kept when a quick click shows another account, or another tab.
#[test]
fn a_quick_click_away_keeps_the_name_typed() {
    let mut w = window();
    let first = w.state().session.mailbox.accounts[0].id;
    let work = named_account(&mut w);
    type_into(&mut w, "Work Name", "s");
    let at = row(&w, first).center();
    quick_click(&mut w, at);
    assert_eq!(in_view(&w).0, Some(first), "the other account is shown");
    let name = w.state().session.mailbox.account(work).unwrap().display_name.clone();
    assert!(name != "Work Name" && name.contains('s'), "{name}");
}

/// Shift+Tab out of a name, or out of an address the account sends from, keeps what was typed, as
/// Tab does.
#[test]
fn shift_tab_keeps_what_was_typed() {
    let mut w = window();
    let work = named_account(&mut w);
    type_into(&mut w, "Work Name", "s");
    shift_tab(&mut w);
    let name = w.state().session.mailbox.account(work).unwrap().display_name.clone();
    assert!(name != "Work Name" && name.contains('s'), "{name}");
    let address = sender(&mut w, work);
    type_into(&mut w, &address, "x");
    shift_tab(&mut w);
    let now = w.state().session.mailbox.account(work).unwrap().sender_addresses[0].email.clone();
    assert!(now != address && now.contains('x'), "{now}");
}

/// An address `work` sends from, in view.
fn sender(w: &mut Window, work: Id) -> String {
    w.state_mut().execute("account.setSenderAddresses", json!({"id": work, "addresses": [{"email": "sales@example.org"}]})).unwrap();
    w.run_steps(3);
    w.query_all_by_value("sales@example.org").find(|n| n.accesskit_node().role() == egui::accesskit::Role::TextInput).unwrap().scroll_to_me();
    w.run_steps(30);
    "sales@example.org".into()
}

/// A quick click on an address's arrow moves it as it was just typed.
#[test]
fn an_address_moved_while_typed_keeps_what_was_typed() {
    let mut w = window();
    let work = named_account(&mut w);
    let address = sender(&mut w, work);
    let kind = w.state().session.mailbox.account(work).unwrap().sender_addresses[0].kind;
    type_into(&mut w, &address, "x");
    let at = hit(&w, "accountsAliasMove", 0).center();
    quick_click(&mut w, at);
    let now = w.state().session.mailbox.account(work).unwrap().sender_addresses[0].clone();
    assert!(now.email != address && now.email.contains('x'), "{}", now.email);
    assert_ne!(now.kind, kind, "moved");
}

/// While a change of the replies is on its way, the question's Save saves nothing and stays, as
/// the bar's Save waits: put back meanwhile, a reply would be taken for one left alone.
#[test]
fn the_questions_save_waits_for_a_change_on_its_way() {
    let mut w = window();
    let (_, jobs, waiting) = replies_on_their_way(&mut w);
    w.get_by_label("Send automatic replies").click();
    w.run_steps(3);
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Save").click();
    w.run_steps(4);
    w.get_by_label("Don't send").click();
    w.run_steps(3);
    let general = hit(&w, "accountsTab", 0).center();
    testing::click(&mut w, general, egui::PointerButton::Primary, 1);
    w.run_steps(3);
    answer(&mut w, "unsavedSave");
    assert_eq!(in_view(&w).1.as_deref(), Some("automaticReplies"), "stays");
    assert!(w.state().accounts_page.unsaved(), "still to be saved");
    assert_eq!(jobs.lock().unwrap().iter().filter(|change| **change).count(), 1);
    assert_eq!(waiting.lock().unwrap().len(), 1);
}

/// The host is told of settings typed and not saved (a browser then asks before its tab closes).
#[test]
fn unsaved_settings_are_told_to_the_host() {
    let mut w = window();
    let dirty = std::rc::Rc::new(std::cell::Cell::new(false));
    let told = dirty.clone();
    work(&mut w);
    let app = w.state_mut();
    app.saved_rev = app.session.rev();
    app.session.dirty = false;
    app.services.on_dirty = Some(Box::new(move |is| told.set(is)));
    w.run_steps(2);
    assert!(!dirty.get());
    type_into(&mut w, "imap.work.example", "s");
    assert!(dirty.get(), "typed and not saved");
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Cancel").click();
    w.run_steps(3);
    assert!(!dirty.get());
}

/// An Exchange server account whose password isn't at hand: Automatic Replies say that it is
/// needed, not that they are being read.
#[test]
fn automatic_replies_ask_for_the_password_they_wait_for() {
    let mut w = window();
    let url = "https://exchange.example.org/EWS/Exchange.asmx";
    let exchange = add(&mut w, json!({"email": "ada@example.org", "kind": "exchange", "ews": {"url": url, "username": "CORP\\ada"}}));
    w.state_mut().services.ews_auto_replies = Some(Box::new(|_| std::sync::mpsc::channel().1));
    accounts(&mut w, json!({"account": exchange, "tab": "automaticReplies"})).unwrap();
    assert!(w.query_by_label_contains("The account's password is needed first").is_some());
    assert!(w.query_by_label_contains("Reading your automatic replies").is_none());
}

/// A press in a text field further down takes the keyboard in the pass of the press, before the
/// field above is drawn again: what was typed there is kept all the same.
#[test]
fn a_click_in_a_field_below_keeps_what_was_typed() {
    let mut w = window();
    let work = named_account(&mut w);
    type_into(&mut w, "work@example.org", "s");
    let below = hit(&w, "accountsYourName", work).center();
    testing::click(&mut w, below, egui::PointerButton::Primary, 1);
    w.run_steps(3);
    let name = w.state().session.mailbox.account(work).unwrap().name.clone();
    assert!(name != "work@example.org" && name.contains('s'), "{name}");
}

/// ✕ on an address that was just edited asks about it as it is now, and removes it.
#[test]
fn an_address_just_edited_is_removed() {
    let mut w = window();
    let work = named_account(&mut w);
    let address = sender(&mut w, work);
    type_into(&mut w, &address, "x");
    let at = hit(&w, "accountsAliasRemove", 0).center();
    testing::click(&mut w, at, egui::PointerButton::Primary, 1);
    w.run_steps(3);
    assert_eq!(w.state().session.mailbox.account(work).unwrap().sender_addresses.len(), 1, "asked first");
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Remove Address").click();
    w.run_steps(3);
    assert!(w.state().session.mailbox.account(work).unwrap().sender_addresses.is_empty());
}

/// Closing the window while a name is being typed takes the name first, then closes by itself.
#[test]
fn closing_takes_a_name_still_being_typed() {
    let mut w = window();
    let work = named_account(&mut w);
    type_into(&mut w, "Work Name", "s");
    assert!(!w.state_mut().close_requested(), "the name first");
    w.run_steps(4);
    let name = w.state().session.mailbox.account(work).unwrap().display_name.clone();
    assert!(name != "Work Name" && name.contains('s'), "{name}");
    assert!(w.state().quit_requested, "then it closes");
}

/// A Save that doesn't reach the server leaves everything as it was typed, before the Save and
/// after it, as a change that can be saved again, and says why on the page.
#[test]
fn replies_the_server_didnt_take_stay_as_typed() {
    let mut w = window();
    let (microsoft, _, waiting) = replies_on_their_way(&mut w);
    w.get_by_label("Send automatic replies").click();
    w.run_steps(3);
    w.get_by_role_and_label(egui::accesskit::Role::Button, "Save").click();
    w.run_steps(4);
    assert!(!w.state().accounts_page.unsaved(), "saved, on its way");
    w.get_by_label("Reply inside my organization").focus();
    w.run_steps(2);
    w.event(egui::Event::Text("Back on Monday.".into()));
    w.run_steps(3);
    let failed = crate::auto_replies::AutoRepliesResult { account: microsoft, error: "the server didn't answer".into(), ..Default::default() };
    waiting.lock().unwrap().pop().expect("the change, on its way").send(failed).unwrap();
    w.run_steps(4);
    assert!(w.state().accounts_page.unsaved(), "to be saved again");
    assert!(w.query_by_label("Reply inside my organization").is_some(), "still on");
    assert!(w.query_all_by_value("Back on Monday.").next().is_some(), "and as typed");
    assert!(w.query_by_label_contains("Your automatic replies weren't changed").is_some(), "and why");
}

/// A JMAP account's other addresses are its server's (#2377): General shows them, with nothing to
/// type, move or remove, and says when there is none.
#[test]
fn a_jmap_accounts_addresses_are_shown_and_not_edited() {
    let mut w = window();
    let jmap = add(
        &mut w,
        json!({"email": "ada@jmap.example", "kind": "jmap", "jmap": {"session": "https://jmap.example/.well-known/jmap", "bearer": true}}),
    );
    accounts(&mut w, json!({"account": jmap, "tab": "general"})).unwrap();
    w.run_steps(4);
    assert!(w.query_by_label("The server lists no other address.").is_some());
    let listed = vec![mailcraft_model::SenderAddress { email: "info@jmap.example".into(), display_name: "Info".into(), ..Default::default() }];
    assert!(w.state_mut().session.mailbox.account_mut(jmap).unwrap().take_server_senders(&listed));
    w.run_steps(4);
    assert!(w.query_by_label("Info <info@jmap.example>").is_some());
    assert!(w.query_by_label_contains("They come from the server with Send/Receive").is_some());
    for edits in ["Add alias", "Add send-as address", "Addresses you may send as", "Remove this address"] {
        assert!(w.query_by_label(edits).is_none(), "{edits}");
    }
}

/// An account's name is shown as the folder pane shows it (#454): what can't be seen is left out,
/// and a name of nothing else is no name.
#[test]
fn an_accounts_name_is_shown_clean() {
    let mut w = window();
    let work = work(&mut w);
    for (name, shown) in [("Wo\u{202e}rk\u{200b}", "Work"), ("\u{200b}\u{202e}", "work@example.org")] {
        w.state_mut().session.mailbox.account_mut(work).unwrap().name = name.into();
        let row = w.state().session.mailbox.account_row(work).unwrap();
        assert_eq!(crate::accounts_page::title(&row), shown);
    }
}

/// Whether an IMAP account's categories go to its mail server (#3355) is on its General tab, at
/// once and by the owner's click alone; Local / Server says where they are.
#[test]
fn keeping_categories_on_the_server_is_on_the_general_tab() {
    let mut w = window();
    let label = "Keep categories on the mail server";
    let local = w.state().session.mailbox.accounts[0].id;
    accounts(&mut w, json!({"account": local, "tab": "general"})).unwrap();
    assert!(w.query_by_label(label).is_none(), "an account of this computer's has no mail server");
    let work = work(&mut w);
    accounts(&mut w, json!({"account": work, "tab": "general"})).unwrap();
    let said = |w: &Window| w.state().session.mailbox.account(work).unwrap().categories_on_server();
    let mark = |w: &Window| {
        let row = w.state().session.mailbox.account_row(work).unwrap();
        let lines = crate::accounts_page::kept::lines(w.state(), &row);
        lines.into_iter().find(|line| line.what == crate::accounts_page::kept::What::Categories).unwrap().mark
    };
    assert_eq!((said(&w), mark(&w)), (None, "Local".to_string()));
    w.get_by_role_and_label(egui::accesskit::Role::Switch, label).scroll_to_me();
    w.run_steps(30);
    // Injected by the control channel: nothing changes.
    w.get_by_role_and_label(egui::accesskit::Role::Switch, label).click();
    for _ in 0..4 {
        w.state_mut().touch_control();
        w.step();
    }
    w.run_steps(6);
    assert_eq!(said(&w), None);
    w.get_by_role_and_label(egui::accesskit::Role::Switch, label).click();
    w.run_steps(3);
    assert_eq!((said(&w), mark(&w)), (Some(true), host_of(&w, work)));
    // Nothing of it waits for Save on the Connection tab.
    accounts(&mut w, json!({"tab": "connection"})).unwrap();
    assert!(!w.state().accounts_page.unsaved() && w.query_by_label(label).is_none());
}

/// An account that has to be signed in again (#1556) needs attention here too, not only in the
/// folder pane and at the top of the window.
#[test]
fn an_account_to_sign_in_again_needs_attention() {
    let mut w = window();
    let work = work(&mut w);
    let waits = |w: &Window| {
        let row = w.state().session.mailbox.account_row(work).unwrap();
        crate::accounts_page::kept::needs_attention(w.state(), &row)
    };
    assert!(!waits(&w));
    w.state_mut().note_sign_in_needed(work, true);
    assert!(waits(&w));
    accounts(&mut w, json!({"account": work, "tab": "connection"})).unwrap();
    assert!(w.query_by_label("The account has to be signed in again.").is_some(), "the Connection tab doesn't say Working");
    w.state_mut().note_sign_in_needed(work, false);
    assert!(!waits(&w));
}

/// Exit, or a close that waited for a save, is held once over settings that aren't saved, and
/// doesn't come again by itself.
#[test]
fn a_close_that_waited_is_not_the_next_close() {
    let mut w = window();
    changed_settings(&mut w);
    w.state_mut().quit_requested = true;
    w.state_mut().closing_after_save = Some(0);
    assert!(!w.state_mut().close_requested());
    assert!(!w.state().quit_requested && w.state().closing_after_save.is_none());
    w.run_steps(3);
    assert!(!w.state().quit_requested && w.state().accounts_page.unsaved());
    assert!(w.state_mut().close_requested(), "the owner's next close leaves them");
}

/// Open… on General's Rules line opens the rules of the account on the page, whichever account's
/// folder Mail has in view.
#[test]
fn rules_open_for_the_account_on_the_page() {
    let mut w = window();
    let work = work(&mut w);
    let first = w.state().session.mailbox.accounts[0].id;
    let inbox = w.state().session.mailbox.folder_of_kind(first, mailcraft_model::FolderKind::Inbox).unwrap();
    w.state_mut().execute("folder.select", json!({"id": inbox})).unwrap();
    accounts(&mut w, json!({"account": work, "tab": "general"})).unwrap();
    let open = hit(&w, "accountsKept", crate::accounts_page::kept::What::Rules as u64).center();
    testing::click(&mut w, open, egui::PointerButton::Primary, 1);
    w.run_steps(3);
    let Some(crate::dialogs::Dialog::Form(crate::forms::Form::Rules(rules))) = &w.state().dialog else { panic!("the Rules window") };
    assert_eq!(rules.shown_account(), work);
}

/// Always Cc (#1996) is on the General tab of an account, set as the field is left; what isn't an
/// address stays in the field with why, and changes nothing. Save on the Connection tab, made
/// before, doesn't put the old one back.
#[test]
fn always_cc_is_on_the_general_tab() {
    let mut w = window();
    let work = work(&mut w);
    let cc = |w: &Window| mailcraft_model::format_list(&w.state().session.mailbox.account(work).unwrap().always_cc);
    let type_in = |w: &mut Window, text: &str| {
        let field = hit(w, "accountsAlwaysCc", work).center();
        testing::click(w, field, egui::PointerButton::Primary, 1);
        w.run_steps(2);
        w.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        w.event(egui::Event::Text(text.into()));
        w.run_steps(2);
        w.key_press(egui::Key::Enter);
        w.run_steps(3);
    };
    accounts(&mut w, json!({"account": work, "tab": "general"})).unwrap();
    w.run_steps(3);
    type_in(&mut w, "sales@lumen.example, nobody");
    assert_eq!(cc(&w), "");
    assert!(w.query_all_by_label_contains("\"nobody\" isn't an e-mail address").count() > 0, "why is said under it");
    type_in(&mut w, "sales@lumen.example");
    assert_eq!(cc(&w), "sales@lumen.example");
    assert_eq!(w.query_all_by_label_contains("isn't an e-mail address").count(), 0);
}

/// What is left of a mailbox's room on its server (#2089) is under Local / Server.
#[test]
fn what_is_left_of_the_room_on_the_server_is_on_the_general_tab() {
    let mut w = window();
    let work = work(&mut w);
    accounts(&mut w, json!({"account": work, "tab": "general"})).unwrap();
    w.run_steps(3);
    assert!(w.state().hit.rect("accountQuota", work).is_none(), "its server hasn't said");
    const GB: u64 = 1 << 30;
    let words = "8.0 GB free of 10.0 GB on the server";
    for (quota, shown) in [(Some(mailcraft_model::Quota { used: 2 * GB, limit: 10 * GB }), true), (None, false)] {
        w.state_mut().session.mailbox.account_mut(work).unwrap().quota = quota;
        w.run_steps(3);
        assert_eq!(w.state().hit.rect("accountQuota", work).is_some(), shown);
        assert_eq!(w.query_by_label(words).is_some(), shown);
    }
}
