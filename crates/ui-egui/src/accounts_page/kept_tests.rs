// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Local / Server (#798): each account says what of it is the same as on its server, from its checks
//! and from where each part's permission stands.

use std::sync::mpsc;

use mailcraft_engine::Session;
use mailcraft_model::{Folder, FolderKind, Id};
use serde_json::json;

use super::kept::{Act, Line, State, What, lines, needs_attention};
use crate::task_sync::Permission;
use crate::{MailApp, Services};

fn app() -> MailApp {
    let mut app = MailApp::new(Session::at(mailcraft_model::Mailbox::with_local_account("", ""), 1_791_993_600, 0), Services::default());
    app.autosave = false;
    app
}

fn add(app: &mut MailApp, params: serde_json::Value) -> Id {
    app.execute("account.add", params).unwrap()["id"].as_u64().unwrap()
}

fn of(app: &MailApp, id: Id) -> Vec<Line> {
    lines(app, &app.session.mailbox.account_row(id).unwrap())
}

fn line(app: &MailApp, id: Id, what: What) -> Line {
    of(app, id).into_iter().find(|line| line.what == what).unwrap_or_else(|| panic!("no {what:?} line"))
}

/// An IMAP account: only its mail is kept with its server, as far back in full as its own setting
/// says (#653); the rest is on this computer, and it has no automatic replies. A Microsoft account
/// still on IMAP says so.
#[test]
fn an_imap_account_keeps_only_its_mail_with_its_server() {
    let mut app = app();
    let id = add(&mut app, json!({"email": "noor@example.org", "incoming": {"host": "imap.mail.example", "security": "tls"}}));
    let all = of(&app, id);
    let whats: Vec<What> = all.iter().map(|line| line.what).collect();
    assert_eq!(
        whats,
        [What::Mail, What::Calendar, What::Contacts, What::Tasks, What::Rules, What::Categories, What::AutomaticReplies, What::JunkMail]
    );
    let mail = line(&app, id, What::Mail);
    assert_eq!(
        (mail.state, mail.mark.as_str(), mail.detail.as_str(), mail.act),
        (State::WithServer, "imap.mail.example", "The last 12 months kept here in full", Some(Act::KeepLess))
    );
    let work = add(
        &mut app,
        json!({"email": "ada@lumen.example", "auth": "oauth2", "provider": "microsoft", "incoming": {"host": "outlook.office365.com"}}),
    );
    assert_eq!(line(&app, work, What::Mail).detail, "Over IMAP · The last 12 months kept here in full");
    for what in [What::Calendar, What::Contacts, What::Tasks, What::Rules, What::Categories, What::JunkMail] {
        assert_eq!(line(&app, id, what).state, State::OnlyHere, "{what:?}");
    }
    assert_eq!(line(&app, id, What::Rules).detail, "None yet");
    assert_eq!(line(&app, id, What::AutomaticReplies).state, State::NotAvailable);
}

/// Messages that couldn't be downloaded need the owner, with a way to try them again.
#[test]
fn messages_left_out_need_attention() {
    let mut app = app();
    let id = add(&mut app, json!({"email": "noor@example.org", "incoming": {"host": "imap.mail.example", "security": "tls"}}));
    let failing = [(4, mailcraft_model::sync::MAX_TRIES)].into();
    app.session.mailbox.folders.push(Folder { id: 9000, account: id, name: "INBOX".into(), kind: FolderKind::Inbox, failing, ..Default::default() });
    let mail = line(&app, id, What::Mail);
    assert_eq!((mail.state, mail.act), (State::Attention, Some(Act::TryAgain)));
    assert_eq!(mail.detail, "1 message was left out because it failed to download.");
}

/// A mailbox on this computer alone has no lines: the card says that in one sentence.
#[test]
fn a_mailbox_on_this_computer_has_no_lines() {
    let app = app();
    let local = app.session.mailbox.accounts[0].id;
    assert!(of(&app, local).is_empty());
}

/// A Microsoft account: its mail as far back as it keeps it, its calendar with the working hours,
/// its contacts; its tasks, rules, categories and automatic replies by where Sync with Outlook's
/// permission stands for each.
#[test]
fn a_microsoft_account_follows_its_permission_for_each_part() {
    let mut app = app();
    let id = add(&mut app, json!({"email": "noor@example.org", "kind": "microsoft"}));
    app.services.graph_tasks = Some(Box::new(|_| mpsc::channel().1));
    let mail = line(&app, id, What::Mail);
    assert_eq!((mail.state, mail.act), (State::WithServer, Some(Act::KeepLess)));
    assert!(mail.detail.ends_with("kept here in full"), "{}", mail.detail);
    assert_eq!(
        line(&app, id, What::Calendar),
        Line { what: What::Calendar, state: State::WithServer, mark: "Microsoft 365".into(), detail: "Working hours too".into(), act: None }
    );
    assert_eq!(line(&app, id, What::Contacts).state, State::WithServer);
    assert_eq!(line(&app, id, What::JunkMail).state, State::OnlyHere);
    // Nothing known against the tasks: kept with To Do.
    assert_eq!(line(&app, id, What::Tasks).state, State::WithServer);
    // Waiting for the owner: only here until Sync with Outlook is on.
    app.session.driver.tasks.perm.insert(id, Permission::Needed);
    let tasks = line(&app, id, What::Tasks);
    assert_eq!((tasks.state, tasks.detail.as_str()), (State::OnlyHere, "Until Sync with Outlook is on"));
    app.session.driver.tasks.perm.insert(id, Permission::Given);
    assert_eq!(line(&app, id, What::Tasks).state, State::WithServer);
}

/// An account whose to-dos this build can't keep says they are only here.
#[test]
fn tasks_are_only_here_without_the_way_to_keep_them() {
    let mut app = app();
    let id = add(&mut app, json!({"email": "noor@example.org", "kind": "microsoft"}));
    assert!(app.services.graph_tasks.is_none());
    assert_eq!(line(&app, id, What::Tasks).state, State::OnlyHere);
}

/// File › Info's line reads the same as before, from Sync with Outlook's state.
#[test]
fn sync_state_is_none_for_an_account_nothing_is_kept_for() {
    let mut app = app();
    let id = add(&mut app, json!({"email": "noor@example.org", "incoming": {"host": "imap.mail.example", "security": "tls"}}));
    assert!(app.sync_state(id).is_none());
    assert!(app.sync_line(id).is_none());
}

/// An Exchange server's certificate waiting for the owner's say: its mail needs the owner, on the
/// Connection tab.
#[test]
fn an_exchange_certificate_waiting_needs_attention() {
    let mut app = app();
    let id = add(&mut app, json!({"email": "ada@example.org", "kind": "exchange", "ews": {"url": "https://mail.example.org/EWS/Exchange.asmx"}}));
    assert_eq!(line(&app, id, What::Mail).state, State::WithServer);
    app.ews_certificate.insert(id, "cd".repeat(32));
    let mail = line(&app, id, What::Mail);
    assert_eq!((mail.state, mail.act), (State::Attention, Some(Act::Connection)));
}

/// An Exchange server account's contacts are kept by its server, named as its mail is; folders the
/// last Send/Receive couldn't read need the owner, and say which.
#[test]
fn an_exchange_account_names_its_server_and_what_couldnt_be_read() {
    let mut app = app();
    let id = add(&mut app, json!({"email": "ada@example.org", "kind": "exchange", "ews": {"url": "https://mail.example.org/EWS/Exchange.asmx"}}));
    let contacts = line(&app, id, What::Contacts);
    assert_eq!((contacts.state, contacts.mark.as_str()), (State::WithServer, "mail.example.org"), "not Microsoft 365");
    app.ews_unreadable.insert(id, vec!["Inbox".into(), "Apollo".into()]);
    let mail = line(&app, id, What::Mail);
    assert_eq!((mail.state, mail.detail.as_str()), (State::Attention, "These folders couldn't be read at the last Send/Receive: Inbox, Apollo"));
    app.ews_unreadable.insert(id, Vec::new());
    assert_eq!(line(&app, id, What::Mail).state, State::WithServer, "none left out");
    // Called what it is, its server's settings or not.
    assert_eq!(super::list_detail(&app.session.mailbox.account_row(id).unwrap()), "Exchange server");
    app.session.mailbox.account_mut(id).unwrap().ews = None;
    assert_eq!(super::list_detail(&app.session.mailbox.account_row(id).unwrap()), "Exchange server", "not IMAP");
}

/// A Zimbra account opens with its mail, and nothing of it is downloaded or sent yet: its mail
/// says so, with no mark of a server, and it is called what it is.
#[test]
fn a_zimbra_account_says_its_mail_isnt_downloaded_yet() {
    let mut app = app();
    let zimbra = mailcraft_model::Account {
        email: "ada@example.org".into(),
        kind: mailcraft_model::AccountKind::Zimbra,
        zimbra: Some(mailcraft_model::ZimbraServer { url: "https://zimbra.example.org".into(), ..Default::default() }),
        ..Default::default()
    };
    let id = app.session.mailbox.add_account(zimbra);
    let mail = line(&app, id, What::Mail);
    assert_eq!((mail.state, mail.mark.as_str(), mail.act), (State::NotAvailable, "Not available", None));
    assert!(mail.detail.contains("MAILCRAFT_ZIMBRA=1"), "{}", mail.detail);
    app.session.zimbra = true;
    assert_eq!(line(&app, id, What::Mail).detail, "MailCraft doesn't download or send its mail yet");
    let row = app.session.mailbox.account_row(id).unwrap();
    assert_eq!(super::list_detail(&row), "Zimbra");
}

/// An account a newer MailCraft added isn't said to be on this computer alone: whatever server it
/// has, this version doesn't know it.
#[test]
fn an_account_a_newer_version_added_is_called_that() {
    let mut app = app();
    let newer = mailcraft_model::Account { email: "ada@jmap.example".into(), kind: mailcraft_model::AccountKind::Unknown, ..Default::default() };
    let id = app.session.mailbox.add_account(newer);
    let row = app.session.mailbox.account_row(id).unwrap();
    assert_eq!(
        (super::list_detail(&row), super::subtitle(&row)),
        ("Added by a newer MailCraft".to_string(), "Added by a newer MailCraft".to_string())
    );
    assert_eq!(super::tabs(&app, &row), [super::Tab::General, super::Tab::Categories], "no Connection: its settings stay as its file has them");
}

/// A shared mailbox that Microsoft won't open, or that no account here can open any more, needs
/// the owner and says why.
#[test]
fn a_shared_mailbox_that_cant_be_opened_needs_attention() {
    let mut app = app();
    let owner = add(&mut app, json!({"email": "nora@northwind.example", "kind": "microsoft", "auth": "oauth2", "directory": "organisation"}));
    let shared =
        app.execute("account.addSharedMailbox", json!({"account": owner, "address": "team@northwind.example"})).unwrap()["id"].as_u64().unwrap();
    let mail = line(&app, shared, What::Mail);
    assert_eq!((mail.state, mail.detail.as_str()), (State::WithServer, "Read with nora@northwind.example's sign-in"));
    app.shared_refused.insert(shared, mailcraft_model::sync::SharedRefusal::NoAccess);
    let mail = line(&app, shared, What::Mail);
    assert_eq!(mail.state, State::Attention);
    assert!(mail.detail.starts_with("You don't have access to team@northwind.example"), "{}", mail.detail);
    app.shared_refused.clear();
    // (Its account taken off Microsoft Graph can't open it.)
    if let Some(a) = app.session.mailbox.accounts.iter_mut().find(|a| a.id == owner) {
        a.kind = mailcraft_model::AccountKind::Imap;
    }
    let mail = line(&app, shared, What::Mail);
    assert_eq!(mail.state, State::Attention);
    assert!(mail.detail.contains("Close Shared Mailbox"), "{}", mail.detail);
}

/// An IMAP account whose contacts server (CardDAV, #209) has listed an address book reads its
/// contacts from there, read-only unless changes are sent to it; before that, they are only here.
#[test]
fn contacts_from_a_contacts_server_are_read_from_it() {
    let mut app = app();
    app.session.switch_dav(None);
    let id = add(&mut app, json!({"email": "noor@example.org", "incoming": {"host": "imap.mail.example", "security": "tls"}}));
    app.execute("account.davSet", json!({"id": id, "contactHomes": ["https://cards.mail.example/noor/"]})).unwrap();
    let contacts = line(&app, id, What::Contacts);
    assert_eq!((contacts.state, contacts.detail.as_str()), (State::OnlyHere, "cards.mail.example hasn't listed an address book yet"));
    let folder = app.session.mailbox.alloc_id();
    let book =
        mailcraft_model::contact_sync::ContactFolder { id: folder, account: id, name: "Work".into(), remote: "B1".into(), ..Default::default() };
    app.session.mailbox.contact_folders.push(book);
    let contacts = line(&app, id, What::Contacts);
    assert_eq!((contacts.state, contacts.mark.as_str()), (State::ReadOnly, "cards.mail.example"));
    mailcraft_engine::cmd::dav_account::answer_sending(&mut app.session, id, None, Some(true)).unwrap();
    assert_eq!(line(&app, id, What::Contacts).state, State::WithServer, "changes go to it");
}

/// Calendars and contacts on two servers are each said to be on their own; a JMAP account's calendar
/// isn't named after its contacts server, and is changed on a calendar server it was given.
#[test]
fn calendars_and_contacts_on_two_servers_each_name_their_own() {
    let mut app = app();
    app.session.switch_dav(None);
    let id = add(&mut app, json!({"email": "noor@example.org", "incoming": {"host": "imap.mail.example", "security": "tls"}}));
    let homes = json!({"id": id, "calendarHomes": ["https://cal.a.example/noor/"], "contactHomes": ["https://cards.b.example/noor/"]});
    app.execute("account.davSet", homes).unwrap();
    assert_eq!(line(&app, id, What::Calendar).mark, "cal.a.example");
    assert_eq!(line(&app, id, What::Contacts).detail, "cards.b.example hasn't listed an address book yet");
    let folder = app.session.mailbox.alloc_id();
    let book =
        mailcraft_model::contact_sync::ContactFolder { id: folder, account: id, name: "Work".into(), remote: "B1".into(), ..Default::default() };
    app.session.mailbox.contact_folders.push(book);
    assert_eq!(line(&app, id, What::Contacts).mark, "cards.b.example");
    let account = app.session.mailbox.account_mut(id).unwrap();
    account.kind = mailcraft_model::AccountKind::Jmap;
    account.jmap = Some(mailcraft_model::JmapServer { session: "https://jmap.c.example/.well-known/jmap".into(), ..Default::default() });
    mailcraft_engine::cmd::dav_account::answer_sending(&mut app.session, id, Some(true), None).unwrap();
    let calendar = line(&app, id, What::Calendar);
    assert_eq!((calendar.state, calendar.mark.as_str()), (State::WithServer, "cal.a.example"));
    let own = mailcraft_model::Calendar {
        id: 9001,
        origin: mailcraft_model::Origin { account: id, id: "C1".into(), ..Default::default() },
        ..Default::default()
    };
    app.session.mailbox.calendars.push(own);
    let calendar = line(&app, id, What::Calendar);
    assert_eq!((calendar.state, calendar.mark.as_str()), (State::ReadOnly, "jmap.c.example"), "its own is only read");
    app.session.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().calendar_homes.clear();
    assert_eq!(line(&app, id, What::Calendar).mark, "jmap.c.example");
}

/// The calendar of a calendar server (CalDAV, #209) is only read, unless changes are sent to it.
#[test]
fn a_calendar_servers_calendar_is_read_only_unless_changes_go_to_it() {
    let mut app = app();
    app.session.switch_dav(None);
    let id = add(&mut app, json!({"email": "noor@example.org", "incoming": {"host": "imap.mail.example", "security": "tls"}}));
    app.execute("account.davSet", json!({"id": id, "calendarHomes": ["https://cal.mail.example/noor/"]})).unwrap();
    let calendar = line(&app, id, What::Calendar);
    assert_eq!((calendar.state, calendar.mark.as_str()), (State::ReadOnly, "cal.mail.example"));
    mailcraft_engine::cmd::dav_account::answer_sending(&mut app.session, id, Some(true), None).unwrap();
    let calendar = line(&app, id, What::Calendar);
    assert_eq!((calendar.state, calendar.mark.as_str(), calendar.detail.as_str()), (State::WithServer, "cal.mail.example", ""));
}

/// A personal Microsoft account whose sending waits for a permission (#2603) says so on its Mail
/// line, under Sync with Outlook, which has the way to give it.
#[test]
fn sending_that_waits_for_a_permission_is_on_the_mail_line() {
    let mut app = app();
    let id = add(&mut app, json!({"email": "ada@example.org", "kind": "microsoft"}));
    assert_ne!(line(&app, id, What::Mail).state, State::Attention);
    app.smtp_send_waits.insert(id);
    let mail = line(&app, id, What::Mail);
    assert_eq!((mail.state, mail.detail.as_str()), (State::Attention, "Sending mail: waiting for your permission"));
}

/// A sign-in that can't read the server's rules says so, and isn't shown as kept with the server.
#[test]
fn rules_that_cant_be_read_say_so() {
    let mut app = app();
    let id = add(&mut app, json!({"email": "noor@example.org", "kind": "microsoft"}));
    app.services.graph_rules = Some(Box::new(|_| mpsc::channel().1));
    assert_eq!(line(&app, id, What::Rules).state, State::WithServer);
    app.session.driver.rules.unreadable.insert(id);
    let rules = line(&app, id, What::Rules);
    assert_eq!((rules.state, rules.detail.as_str()), (State::NotShown, "The server's rules can't be read with this sign-in"));
}

/// A list from the server is read-only until MailCraft knows that it may change it, as the
/// Categories tab has it.
#[test]
fn a_category_list_not_looked_at_yet_is_read_only() {
    let mut app = app();
    let id = add(&mut app, json!({"email": "noor@example.org", "kind": "microsoft", "auth": "oauth2"}));
    app.session.mailbox.account_categories.insert(id, Vec::new());
    app.session.mailbox.server_categories.insert(id, Default::default());
    app.session.mailbox.synced_categories.insert(id, Default::default());
    assert!(app.session.mailbox.categories_read_only(id).is_some());
    assert_eq!(line(&app, id, What::Categories).state, State::ReadOnly);
    app.category_sync.perm.insert(id, Permission::Given);
    assert_eq!(line(&app, id, What::Categories).state, State::WithServer);
}

/// A calendar or contacts server that wants a password of its own that nothing here has waits for
/// the owner: its line says so, with the way to give it, and the account is marked in the list.
#[test]
fn a_server_that_wants_its_password_needs_attention() {
    let mut app = app();
    app.session.switch_dav(None);
    let id = add(&mut app, json!({"email": "noor@example.org", "incoming": {"host": "imap.mail.example", "security": "tls"}}));
    let homes = json!({"id": id, "calendarHomes": ["https://cal.mail.example/noor/"], "contactHomes": ["https://cards.mail.example/noor/"], "separatePassword": true});
    app.execute("account.davSet", homes).unwrap();
    for (what, said) in [(What::Calendar, "The calendar server needs its password."), (What::Contacts, "The contacts server needs its password.")] {
        let line = line(&app, id, what);
        assert_eq!((line.state, line.detail.as_str(), line.act), (State::Attention, said, Some(Act::DavPassword)));
    }
    assert!(needs_attention(&app, &app.session.mailbox.account_row(id).unwrap()));
    // With the password of the mail account, nothing is asked for.
    app.execute("account.davSet", json!({"id": id, "separatePassword": false})).unwrap();
    assert_eq!(line(&app, id, What::Calendar).state, State::ReadOnly);
    assert!(!needs_attention(&app, &app.session.mailbox.account_row(id).unwrap()));
}
