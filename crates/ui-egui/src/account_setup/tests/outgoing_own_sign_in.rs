// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #1089: the outgoing server may sign in with a user name and password of its own.

use super::*;

fn account_with_outgoing(app: &mut MailApp) -> Id {
    app.execute(
        "account.add",
        json!({"email": "noor@lumen.example",
            "incoming": {"host": "imap.lumen.example", "port": 993, "security": "tls"},
            "outgoing": {"host": "smtp.lumen.example", "port": 587, "security": "startTls"}}),
    )
    .unwrap()["id"]
        .as_u64()
        .unwrap()
}

#[test]
fn account_settings_keeps_the_outgoing_sign_in_with_its_server() {
    let mut app = app(true);
    let id = account_with_outgoing(&mut app);
    let mut h = open(app, json!({"id": id}));
    h.run();
    let tick = "My outgoing server uses different sign-in details";
    assert!(h.query_by_label(tick).is_some());
    h.get_by_label(tick).click();
    h.run();
    let w = wizard(&h).unwrap();
    assert!(w.outgoing_own_sign_in);
    assert_eq!(w.edit_command(), Some(("account.edit", json!({"id": id, "outgoingOwnSignIn": true, "outgoingUsername": ""}))));

    // A name of its own, and a password that never reaches the mailbox file.
    wizard_mut(&mut h).outgoing_username = "relay@lumen.example".into();
    wizard_mut(&mut h).outgoing_password.0 = "relay-secret".into();
    h.run();
    let w = wizard(&h).unwrap();
    assert_eq!(w.edit_command(), Some(("account.edit", json!({"id": id, "outgoingOwnSignIn": true, "outgoingUsername": "relay@lumen.example"}))));
    assert!(w.account().unwrap().outgoing_own_sign_in);
    assert_eq!(w.account().unwrap().outgoing_username, "relay@lumen.example");
}

#[test]
fn a_new_account_needs_the_outgoing_password_and_is_checked_with_it() {
    let mut w = AccountSetup::blank(Page::Password);
    w.email = "noor@lumen.example".into();
    w.incoming = ServerFields { host: "imap.lumen.example".into(), port: String::new(), security: Security::Tls };
    w.outgoing = ServerFields { host: "smtp.lumen.example".into(), port: String::new(), security: Security::StartTls };
    w.outgoing_own_sign_in = true;
    w.outgoing_username = "relay@lumen.example".into();
    // Said, rather than an account added with a password nobody gave.
    assert_eq!(w.settings_problem(true).as_deref(), Some("Type the outgoing server's password"));
    w.outgoing_password.0 = "relay-secret".into();
    assert_eq!(w.settings_problem(true), None);
    let (_, params) = w.add_command("").unwrap();
    assert_eq!(params["outgoingOwnSignIn"], true);
    assert_eq!(params["outgoingUsername"], "relay@lumen.example");

    // The host is given the outgoing password apart from the account's.
    let mut app = app(false);
    let checked = checks(&mut app, Some(Ok(())));
    let mut h = open(app, json!({}));
    connect(&mut h, "noor@lumen.example");
    assert_eq!(page(&h), Some(Page::Password));
    type_password(&mut h);
    wizard_mut(&mut h).outgoing_own_sign_in = true;
    wizard_mut(&mut h).outgoing_username = "relay@lumen.example".into();
    wizard_mut(&mut h).outgoing_password.0 = "relay-secret".into();
    click(&mut h, "Connect");
    let asked = checked.lock().unwrap();
    assert_eq!(asked.len(), 1, "the host was asked once");
    assert_eq!(asked[0].2.as_deref(), Some("relay-secret"));
    assert_eq!(asked[0].1, TYPED);
}

#[test]
fn a_send_receive_carries_the_outgoing_servers_own_name_and_password() {
    let mut app = app(true);
    let id = account_with_outgoing(&mut app);
    app.execute("account.edit", json!({"id": id, "outgoingOwnSignIn": true, "outgoingUsername": "relay@lumen.example"})).unwrap();
    app.adopt_password(id, TYPED.into());
    app.adopt_outgoing_password(id, "relay-secret".into());
    // A message waiting to go: only then is the outgoing password needed.
    let outbox = app.session.mailbox.folder_of_kind(id, mailcraft_model::FolderKind::Outbox).unwrap();
    app.session
        .mailbox
        .add_message(mailcraft_model::Message {
            account: id,
            folder: outbox,
            to: vec![mailcraft_model::Address::new("Bob", "bob@example.org")],
            subject: "Waiting".into(),
            ..Default::default()
        })
        .unwrap();

    let seen: Log<SyncRequest> = Default::default();
    let log = seen.clone();
    app.services.sync = Some(Box::new(move |request| {
        log.lock().unwrap().push(request);
        let (_tx, rx) = std::sync::mpsc::channel();
        rx
    }));
    app.execute("ui.sync", json!({"account": id})).unwrap();
    let asked = seen.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].smtp_username.as_deref(), Some("relay@lumen.example"));
    assert_eq!(asked[0].smtp_password.as_deref(), Some("relay-secret"));
    assert_eq!(asked[0].password, TYPED);
}

#[test]
fn a_run_with_nothing_to_send_does_not_need_the_outgoing_password() {
    let mut app = app(true);
    let id = account_with_outgoing(&mut app);
    app.execute("account.edit", json!({"id": id, "outgoingOwnSignIn": true, "outgoingUsername": "relay@lumen.example"})).unwrap();
    app.adopt_password(id, TYPED.into());
    // No outgoing password at all.

    let seen: Log<SyncRequest> = Default::default();
    let log = seen.clone();
    app.services.sync = Some(Box::new(move |request| {
        log.lock().unwrap().push(request);
        let (_tx, rx) = std::sync::mpsc::channel();
        rx
    }));
    app.execute("ui.sync", json!({"account": id})).unwrap();
    let asked = seen.lock().unwrap();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].smtp_password, None, "nothing waits to be sent");
    assert_eq!(asked[0].smtp_username.as_deref(), Some("relay@lumen.example"));
}

#[test]
fn a_quiet_run_with_mail_to_send_waits_rather_than_asking_for_the_outgoing_password() {
    let mut app = app(true);
    let id = account_with_outgoing(&mut app);
    app.execute("account.edit", json!({"id": id, "outgoingOwnSignIn": true, "outgoingUsername": "relay@lumen.example"})).unwrap();
    app.adopt_password(id, TYPED.into());
    let outbox = app.session.mailbox.folder_of_kind(id, mailcraft_model::FolderKind::Outbox).unwrap();
    app.session
        .mailbox
        .add_message(mailcraft_model::Message {
            account: id,
            folder: outbox,
            to: vec![mailcraft_model::Address::new("Bob", "bob@example.org")],
            subject: "Waiting".into(),
            ..Default::default()
        })
        .unwrap();
    app.services.sync = Some(Box::new(|_| {
        let (_tx, rx) = std::sync::mpsc::channel();
        rx
    }));
    let error = app.execute("ui.sync", json!({"account": id, "quiet": true})).unwrap_err();
    assert!(error.contains("outgoing server's password"), "{error}");
}
