// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! An account's calendar and contacts servers (#209): the switch, the settings, the refusals.

use mailcraft_model::{AccountKind, DavCollectionState, Id};
use serde_json::json;

use crate::agent::{Access, Class, classify};
use crate::{CmdError, Session};

const SYNC: [&str; 4] = ["sync.davRequest", "sync.applyDav", "sync.davChanges", "sync.applyDavUploaded"];

/// A session with an IMAP account and the feature switched on.
fn session() -> (Session, Id) {
    let mut s = Session::empty();
    s.dav_enabled = true;
    let id = s
        .run("account.add", &json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}, "outgoing": {"host": "smtp.example.org"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    (s, id)
}

fn set(s: &mut Session, id: Id) {
    let said = s
        .run(
            "account.davSet",
            &json!({"id": id, "calendarHomes": ["https://dav.example.org/cal/ada/"], "contactHomes": ["https://cards.example.org/ada/"], "username": " ada "}),
        )
        .unwrap();
    assert_eq!((said["origins"].clone(), said["changedServer"].clone()), (json!(2), json!(false)));
}

#[test]
fn the_commands_are_there_and_switched_off_until_the_host_says() {
    let mut s = Session::empty();
    assert!(!s.dav_enabled, "off until a host switches it on");
    let id = s.run("account.add", &json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}})).unwrap()["id"].as_u64().unwrap();
    for command in ["account.davAdd", "account.davSet", "sync.davRequest", "sync.applyDav", "sync.davChanges", "sync.applyDavUploaded"] {
        assert!(s.registry.get(command).is_some(), "{command}");
        assert!(!s.enabled(command), "{command}");
        let said = s.run(command, &json!({"id": id, "calendarHomes": ["https://dav.example.org/"]}));
        assert!(matches!(said, Err(CmdError::Disabled(_))), "{command}: {said:?}");
    }
    assert!(s.mailbox.account(id).unwrap().dav.is_none(), "nothing was kept");
    // Turning it off is always allowed: settings a file brought can be put away.
    assert!(s.enabled("account.davOff"));
    assert_eq!(s.run("account.davOff", &json!({"id": id})).unwrap()["off"], false);
    s.dav_enabled = true;
    assert!(s.enabled("account.davAdd"));
    assert!(s.enabled("account.davSet"));
}

#[test]
fn the_desktop_app_reads_by_default_and_writes_only_when_told_to() {
    let mut s = Session::empty();
    assert!(!s.dav_writes_on());
    for (said, reads, writes) in
        [(None, true, false), (Some(""), true, false), (Some("yes"), true, false), (Some("0"), false, false), (Some("1"), true, true)]
    {
        s.switch_dav(said);
        assert_eq!((s.dav_enabled, s.dav_writes_on()), (reads, writes), "{said:?}");
    }
    s.dav_enabled = false;
    assert!(!s.dav_writes_on(), "nothing goes up to a server that isn't read");
}

#[test]
fn settings_are_kept_changed_and_put_away() {
    let (mut s, id) = session();
    set(&mut s, id);
    let dav = s.mailbox.account(id).unwrap().dav.clone().unwrap();
    assert_eq!((dav.calendar_homes.len(), dav.contact_homes.len(), dav.username.as_str()), (1, 1, "ada"));
    // What isn't named stays; the password flag is no other server.
    s.mailbox
        .account_mut(id)
        .unwrap()
        .dav
        .as_mut()
        .unwrap()
        .collections
        .push(DavCollectionState { href: "https://dav.example.org/cal/ada/w/".into(), ..Default::default() });
    let said = s.run("account.davSet", &json!({"id": id, "separatePassword": true})).unwrap();
    assert_eq!(said["changedServer"], false);
    let dav = s.mailbox.account(id).unwrap().dav.clone().unwrap();
    assert!(dav.separate_password && dav.collections.len() == 1 && dav.calendar_homes.len() == 1);
    // Another home is another server: what was known of the old one's collections is forgotten.
    let said = s.run("account.davSet", &json!({"id": id, "calendarHomes": ["https://dav2.example.org/cal/"]})).unwrap();
    assert_eq!(said["changedServer"], true);
    let dav = s.mailbox.account(id).unwrap().dav.clone().unwrap();
    assert!(dav.collections.is_empty() && dav.contact_homes.len() == 1);
    // Away it goes, and it was one.
    assert_eq!(s.run("account.davOff", &json!({"id": id})).unwrap()["off"], true);
    assert!(s.mailbox.account(id).unwrap().dav.is_none());
    assert_eq!(s.run("account.davOff", &json!({"id": id})).unwrap()["off"], false);
}

#[test]
fn what_cannot_be_used_is_refused_and_changes_nothing() {
    let (mut s, id) = session();
    set(&mut s, id);
    let kept = s.mailbox.account(id).unwrap().dav.clone();
    for bad in [
        json!({"id": id, "calendarHomes": ["http://dav.example.org/"]}),
        json!({"id": id, "calendarHomes": ["https://user:pw@dav.example.org/"]}),
        json!({"id": id, "calendarHomes": ["https://outlook.office365.com/dav/"]}),
        json!({"id": id, "contactHomes": ["https://www.googleapis.com/carddav/v1/"]}),
        json!({"id": id, "calendarHomes": [], "contactHomes": []}),
        json!({"id": id, "calendarHomes": (0..9).map(|n| format!("https://d.example.org/{n}/")).collect::<Vec<_>>()}),
        json!({"id": id, "calendarHomes": "https://dav.example.org/"}),
        json!({"id": id, "calendarHomes": [5]}),
        json!({"id": id, "username": "a\r\nb"}),
        json!({"id": id, "username": 5}),
        json!({"id": id, "trusted": "nope"}),
        json!({"id": id, "separatePassword": "yes"}),
        json!({"id": 9999}),
        json!({"id": "x"}),
        json!({}),
    ] {
        assert!(s.run("account.davSet", &bad).is_err(), "{bad}");
        assert_eq!(s.mailbox.account(id).unwrap().dav, kept, "{bad}");
    }
    // No address is said back in an error: it may name an organisation's servers.
    let said = s.run("account.davSet", &json!({"id": id, "calendarHomes": ["https://secret-host.example.org/x y"]})).unwrap_err().to_string();
    assert!(!said.contains("secret-host"), "{said}");
}

#[test]
fn only_an_account_with_a_server_of_its_own_may_have_one() {
    let (mut s, imap) = session();
    let local = s.run("account.add", &json!({"email": "grace@example.org", "kind": "local"})).unwrap()["id"].as_u64().unwrap();
    let graph = s.run("account.add", &json!({"email": "linus@example.org", "kind": "microsoft"})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.account(graph).unwrap().kind, AccountKind::Microsoft);
    let shared = s.mailbox.account(imap).unwrap().clone();
    let shared = mailcraft_model::Account { id: 77, email: "team@example.org".into(), shared_of: Some(imap), ..shared };
    s.mailbox.accounts.push(shared);
    for id in [local, graph, 77] {
        let said = s.run("account.davSet", &json!({"id": id, "calendarHomes": ["https://dav.example.org/"]}));
        assert!(matches!(said, Err(CmdError::Failed(_))), "{id}: {said:?}");
        assert!(s.mailbox.account(id).unwrap().dav.is_none());
    }
    let jmap = s
        .run("account.add", &json!({"email": "jo@example.org", "kind": "jmap", "jmap": {"session": "https://jmap.example.org/session"}}))
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    assert!(s.run("account.davSet", &json!({"id": jmap, "calendarHomes": ["https://dav.example.org/"]})).is_ok());
}

#[test]
fn the_host_side_refuses_what_is_not_built_and_asks_what_is() {
    let (mut s, id) = session();
    // Switched on, but no account has a server yet: out of reach, with the reason.
    for command in ["sync.davRequest", "sync.davChanges"] {
        assert!(matches!(s.run(command, &json!({})), Err(CmdError::Disabled(_))), "{command}");
    }
    set(&mut s, id);
    for command in SYNC {
        assert!(s.enabled(command), "{command}");
    }
    // (Calendars down is built, D5; changes going up are D6.)
    assert!(s.run("sync.davRequest", &json!({"account": id})).is_ok());
    for command in ["sync.davChanges", "sync.applyDavUploaded"] {
        let said = s.run(command, &json!({"account": id, "result": {}}));
        assert!(matches!(said, Err(CmdError::Failed(_))), "{command}: {said:?}");
    }
    // A download that isn't for an account here is refused.
    assert!(s.run("sync.applyDav", &json!({"result": {}})).is_err());
    // Junk of every shape is refused and changes nothing.
    let kept = s.mailbox.account(id).unwrap().dav.clone();
    for junk in [json!(null), json!([]), json!("x"), json!({"account": -1}), json!({"result": {"deep": [[[]]]}}), json!({"account": 1e300})] {
        for command in SYNC.into_iter().chain(["account.davSet", "account.davOff"]) {
            let _ = s.run(command, &junk);
        }
    }
    assert_eq!(s.mailbox.account(id).unwrap().dav, kept);
}

#[test]
fn an_agent_may_not_choose_where_a_password_goes() {
    let (s, id) = session();
    for command in ["account.davAdd", "account.davSet", "account.davOff"] {
        assert_eq!(classify(&s, command, &json!({"id": id})), Access::Owner(Class::Accounts), "{command}");
    }
    for command in SYNC {
        assert_eq!(classify(&s, command, &json!({})), Access::Never, "{command}");
    }
}

#[test]
fn the_settings_survive_the_mailbox_file() {
    let (mut s, id) = session();
    set(&mut s, id);
    s.run("account.davSet", &json!({"id": id, "trusted": "AB".repeat(32), "separatePassword": true})).unwrap();
    s.mailbox.account_mut(id).unwrap().dav.as_mut().unwrap().collections.push(DavCollectionState {
        href: "https://dav.example.org/cal/ada/w/".into(),
        sync_token: "T-1".into(),
        ..Default::default()
    });
    let text = serde_json::to_string(&s.mailbox).unwrap();
    assert!(!text.contains("password\":\""), "no password is among it");
    let back: mailcraft_model::Mailbox = serde_json::from_str(&text).unwrap();
    assert_eq!(back.account(id).unwrap().dav, s.mailbox.account(id).unwrap().dav);
    assert_eq!(back.account(id).unwrap().dav.as_ref().unwrap().collections[0].sync_token, "T-1");
}

#[test]
fn an_account_that_only_lives_here_has_no_server_to_keep() {
    let (mut s, id) = session();
    set(&mut s, id);
    s.run("account.edit", &json!({"id": id, "incoming": null, "outgoing": null})).unwrap();
    let a = s.mailbox.account(id).unwrap();
    assert_eq!(a.kind, AccountKind::Local);
    assert!(a.dav.is_none());
}

/// An Exchange server account's calendar servers always have a password of their own: its mail
/// password is never theirs, whatever the command was asked (#1971).
#[test]
fn an_exchange_server_accounts_servers_always_have_their_own_password() {
    let (mut s, id) = session();
    s.mailbox.account_mut(id).unwrap().kind = AccountKind::Exchange;
    s.run("account.davSet", &json!({"id": id, "calendarHomes": ["https://dav.example.org/cal/ada/"], "separatePassword": false})).unwrap();
    assert!(s.mailbox.account(id).unwrap().dav.as_ref().unwrap().separate_password);
}

/// So do a JMAP account's when it signs in with a bearer token, which is no password for other
/// servers; one that signs in with a password keeps the owner's choice (#1014).
#[test]
fn a_bearer_jmap_accounts_servers_always_have_their_own_password() {
    for (bearer, separate) in [(true, true), (false, false)] {
        let (mut s, id) = session();
        let a = s.mailbox.account_mut(id).unwrap();
        a.kind = AccountKind::Jmap;
        a.jmap = Some(mailcraft_model::JmapServer { session: "https://jmap.example.org/session".into(), bearer });
        s.run("account.davSet", &json!({"id": id, "calendarHomes": ["https://dav.example.org/cal/ada/"], "separatePassword": false})).unwrap();
        assert_eq!(s.mailbox.account(id).unwrap().dav.as_ref().unwrap().separate_password, separate, "bearer: {bearer}");
    }
}

/// And an account that signs in with OAuth: its token is no password for other servers (#2408).
#[test]
fn an_oauth_accounts_servers_always_have_their_own_password() {
    let (mut s, id) = session();
    s.mailbox.account_mut(id).unwrap().oauth = Some(mailcraft_model::OAuth::default());
    s.run("account.davSet", &json!({"id": id, "calendarHomes": ["https://dav.example.org/cal/ada/"], "separatePassword": false})).unwrap();
    assert!(s.mailbox.account(id).unwrap().dav.as_ref().unwrap().separate_password);
}

#[test]
fn standalone_dav_account_is_added_without_mail_folders_and_removed_on_dav_off() {
    let (mut s, _) = session();
    let count_before = s.mailbox.accounts.len();

    // Missing both calendarHomes and contactHomes is refused.
    for bad in [
        json!({}),
        json!({"calendarHomes": [], "contactHomes": []}),
        json!({"calendarHomes": ["http://dav.example.org/"]}),
        json!({"name": 42, "calendarHomes": ["https://dav.example.org/cal/"]}),
    ] {
        assert!(s.run("account.davAdd", &bad).is_err(), "{bad}");
    }
    assert_eq!(s.mailbox.accounts.len(), count_before);

    // Explicit name + calendarHomes + contactHomes.
    let said = s
        .run(
            "account.davAdd",
            &json!({
                "name": "Nextcloud",
                "calendarHomes": ["https://dav.example.org/cal/ada/"],
                "contactHomes": ["https://cards.example.org/ada/"],
                "username": "ada"
            }),
        )
        .unwrap();
    let id = said["id"].as_u64().unwrap();
    assert_eq!(said["origins"], 2);
    let account = s.mailbox.account(id).unwrap();
    assert_eq!(account.kind, AccountKind::Dav);
    assert_eq!(account.name, "Nextcloud");
    assert!(account.email.is_empty());
    assert!(account.dav.as_ref().unwrap().separate_password);
    assert!(s.mailbox.folders.iter().all(|f| f.account != id));

    // Empty or missing username is refused on davAdd (P1.10).
    assert!(s.run("account.davAdd", &json!({"contactHomes": ["https://cards.example.org:8443/bob/"]})).is_err());
    assert!(s.run("account.davAdd", &json!({"contactHomes": ["https://cards.example.org:8443/bob/"], "username": "  "})).is_err());

    // Name fallback: username.
    let by_user =
        s.run("account.davAdd", &json!({"calendarHomes": ["https://dav.example.org/cal/"], "username": "bob"})).unwrap()["id"].as_u64().unwrap();
    assert_eq!(s.mailbox.account(by_user).unwrap().name, "bob");

    // Add a contact folder to verify account.davOff cleans it up along with the account.
    let cf_id = s.mailbox.alloc_id();
    s.mailbox.contact_folders.push(mailcraft_model::contact_sync::ContactFolder {
        id: cf_id,
        account: id,
        name: "Personal".into(),
        ..Default::default()
    });
    let off = s.run("account.davOff", &json!({"id": id})).unwrap();
    assert_eq!(off["off"], true);
    assert!(s.mailbox.account(id).is_none());
    assert!(s.mailbox.contact_folders.iter().all(|f| f.account != id));
}

#[test]
fn dav_add_and_off_clear_undo_history_and_keep_placeholder() {
    let mut s = Session::new(mailcraft_model::Mailbox::with_local_account("", ""));
    s.dav_enabled = true;
    let mail_id = s.mailbox.add_account(mailcraft_model::Account { kind: AccountKind::Imap, email: "ada@example.org".into(), ..Default::default() });
    let inbox = s.mailbox.folder_of_kind(mail_id, mailcraft_model::FolderKind::Inbox).unwrap();
    let m = s.mailbox.add_message(mailcraft_model::Message { folder: inbox, subject: "hi".into(), ..Default::default() }).unwrap();
    s.run("mail.flag", &json!({"ids": [m]})).unwrap();
    assert!(s.can_undo());

    // P1.5: account.davAdd clears undo history.
    let dav_id =
        s.run("account.davAdd", &json!({"name": "DAV", "calendarHomes": ["https://dav.example.org/cal/"], "username": "ada"})).unwrap()["id"]
            .as_u64()
            .unwrap();
    assert!(!s.can_undo(), "cannot undo past account.davAdd");

    // P1.6: removing the only mail account while a DAV account exists must reinsert placeholder.
    s.run("account.remove", &json!({"id": mail_id})).unwrap();
    assert!(s.mailbox.accounts.iter().any(|a| a.kind != AccountKind::Dav));
    assert!(s.mailbox.account(dav_id).is_some());

    // Make another undoable change, then account.davOff: undo history must be cleared and placeholder kept.
    let m2 = s.mailbox.messages.keys().next().copied();
    if let Some(id) = m2 {
        s.run("mail.flag", &json!({"ids": [id]})).unwrap();
        assert!(s.can_undo());
    }
    s.run("account.davOff", &json!({"id": dav_id})).unwrap();
    assert!(!s.can_undo(), "cannot undo past account.davOff");
    assert!(s.mailbox.accounts.iter().any(|a| a.kind != AccountKind::Dav));
}

#[test]
fn dav_add_cap_edit_refusal_rename_and_servers_text() {
    let mut s = Session::new(mailcraft_model::Mailbox::default());
    s.dav_enabled = true;
    let dav_id = s.run("account.davAdd", &json!({"name": "Initial", "calendarHomes": ["https://dav.example.org/cal/"], "username": "ada"})).unwrap()
        ["id"]
        .as_u64()
        .unwrap();

    // P1.9: account.edit refuses AccountKind::Dav.
    assert!(s.run("account.edit", &json!({"id": dav_id, "name": "Nope"})).is_err());

    // P1.8 & CL1.6: account.davSet renames AccountKind::Dav, strips CR/LF, and caps at 254 UTF-8 chars.
    let long = format!("a\r\n{}", "é".repeat(260));
    s.run("account.davSet", &json!({"id": dav_id, "name": long})).unwrap();
    let renamed = &s.mailbox.account(dav_id).unwrap().name;
    assert!(!renamed.contains('\r') && !renamed.contains('\n'));
    assert_eq!(renamed.chars().count(), 254);

    // CL1.5: servers_text omits "no server, " for AccountKind::Dav.
    let text = super::account::servers_text(s.mailbox.account(dav_id).unwrap());
    assert!(!text.contains("no server"), "{text}");
    assert!(text.contains("dav https://dav.example.org"), "{text}");

    // P1.3: file::servers_in includes AccountKind::Dav.
    let bytes = crate::io::write_mailbox(&s.mailbox).unwrap();
    let path = std::env::temp_dir().join(format!("mailcraft_dav_only_{}.mailcraft", std::process::id()));
    std::fs::write(&path, bytes).unwrap();
    let desc = super::file::servers_in(&json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);
    assert!(desc.contains("dav https://dav.example.org"), "{desc}");

    // P1.17: calendar.setDefault and contacts.setDefault are not SAFE for agent.
    assert_eq!(crate::agent::access("calendar.setDefault"), Some(crate::agent::Access::Owner(crate::agent::Class::Accounts)));
    assert_eq!(crate::agent::access("contacts.setDefault"), Some(crate::agent::Access::Owner(crate::agent::Class::Accounts)));

    // P1.7: MAX_ACCOUNTS cap enforced on account.davAdd.
    while s.mailbox.accounts.len() < 50 {
        let n = s.mailbox.accounts.len();
        s.run("account.davAdd", &json!({"calendarHomes": ["https://dav.example.org/cal/"], "username": format!("u{n}")})).unwrap();
    }
    assert!(s.run("account.davAdd", &json!({"calendarHomes": ["https://dav.example.org/cal/"], "username": "over"})).is_err());
}

#[test]
fn wave2_dav_visibility_validation_agent_bind_and_automatic_defaults() {
    let mut s = Session::new(mailcraft_model::Mailbox::default());
    s.dav_enabled = true;
    let mail_id = s.mailbox.add_account(mailcraft_model::Account { kind: AccountKind::Imap, email: "ada@example.org".into(), ..Default::default() });
    let dav_id = s
        .run(
            "account.davAdd",
            &json!({"name": "Nextcloud", "calendarHomes": ["https://dav.example.org/cal/"], "contactHomes": ["https://dav.example.org/card/"], "username": "ada"}),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let dav_cal = s.mailbox.alloc_id();
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: dav_cal,
        name: "NC Cal".into(),
        origin: mailcraft_model::Origin { account: dav_id, id: "https://dav.example.org/cal/work/".into(), ..Default::default() },
        rights: mailcraft_model::Rights::Edit,
        ..Default::default()
    });

    // W2.1.1: calendar_groups, account.list, file.info all include AccountKind::Dav.
    assert!(super::calendar_settings::calendar_groups(&s).iter().any(|g| g.account == dav_id));
    let listed = s.run("account.list", &json!({})).unwrap();
    assert!(listed["accounts"].as_array().unwrap().iter().any(|a| a["id"] == dav_id));
    let info = s.run("file.info", &json!({})).unwrap();
    assert!(info["accounts"].as_array().unwrap().iter().any(|a| a["id"] == dav_id));

    // W2.1.2: account.davSet refuses empty username on AccountKind::Dav; clean_name strips all control chars; default_dav_name caps at 254.
    assert!(s.run("account.davSet", &json!({"id": dav_id, "username": "  "})).is_err());
    s.run("account.davSet", &json!({"id": dav_id, "name": "My\t\x07\u{001b}DAV"})).unwrap();
    assert_eq!(s.mailbox.account(dav_id).unwrap().name, "My   DAV");
    let long_name = "x".repeat(260);
    s.run("account.davSet", &json!({"id": dav_id, "name": long_name})).unwrap();
    assert_eq!(s.mailbox.account(dav_id).unwrap().name.chars().count(), 254);
    let long_home =
        format!("https://{}.{}.{}.{}.{}.example.org:8443/cal/", "a".repeat(55), "b".repeat(55), "c".repeat(55), "d".repeat(55), "e".repeat(15));
    let long_srv = mailcraft_model::DavServer { calendar_homes: vec![long_home], ..Default::default() };
    assert_eq!(super::dav_account::default_dav_name(&long_srv).chars().count(), 254);

    // W2.1.3: calendar.setDefault binds to Object::Calendar (not Event); dav_identity hashes account.name.
    assert_eq!(crate::agent::bind::object("calendar.setDefault"), Some(crate::agent::bind::Object::Calendar));
    assert_eq!(crate::agent::bind::object("contacts.setDefault"), Some(crate::agent::bind::Object::Mailbox));
    let what = crate::agent::what_it_does(&s, "account.davSet", &json!({"id": dav_id}));
    let shown = crate::agent::bind::Shown::new(&s, "account.davSet", &json!({"id": dav_id}), &what).unwrap();
    assert!(shown.check(&s, "account.davSet", &json!({"id": dav_id})).is_ok());
    s.mailbox.account_mut(dav_id).unwrap().name = "Renamed".into();
    assert!(shown.check(&s, "account.davSet", &json!({"id": dav_id})).is_err());

    // W2.1.4: what_it_does uses account.name for Dav and warns about empty mailbox when removing last mail account.
    let desc_dav = crate::agent::what_it_does(&s, "account.remove", &json!({"id": dav_id}));
    assert!(desc_dav.contains("Renamed") && !desc_dav.contains("Local mailbox"), "{desc_dav}");
    let desc_mail = crate::agent::what_it_does(&s, "account.remove", &json!({"id": mail_id}));
    assert!(desc_mail.contains("the only account: leaves an empty mailbox"), "{desc_mail}");

    // W2.1.5: automatic_event_calendar skips read-only current_calendar and ignores default_calendar_id.
    let ro_cal = s.mailbox.alloc_id();
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: ro_cal,
        name: "ReadOnly".into(),
        rights: mailcraft_model::Rights::Read,
        ..Default::default()
    });
    s.view.in_calendar = ro_cal;
    s.mailbox.default_calendar_id = Some(dav_cal);
    let auto_cal = super::calendar::automatic_event_calendar(&s);
    assert_ne!(auto_cal, ro_cal);
    assert!(s.mailbox.calendar(auto_cal).unwrap().can_edit());

    // W2.1.5: automatic_contact_folder ignores shown_folder and default_contact_folder_id.
    let cf_id = s
        .mailbox
        .add_contact_folder(mailcraft_model::contact_sync::ContactFolder {
            id: 0,
            account: dav_id,
            remote: "https://dav.example.org/card/".into(),
            name: "Book".into(),
            writable: true,
            ..Default::default()
        })
        .unwrap();
    s.view.people_folder = Some(0);
    s.mailbox.default_contact_folder_id = Some(0);
    assert_eq!(super::contacts_remote::automatic_contact_folder(&s), Ok(cf_id));
}

#[test]
fn default_and_automatic_event_calendar_skip_dav_when_dav_writes_off() {
    let mut s = Session::new(mailcraft_model::Mailbox::with_local_account("ada@example.org", "Ada"));
    s.dav_enabled = true;
    s.dav_writes = false;
    let local_cal = s.mailbox.calendars[0].id;
    let dav_id = s.run("account.davAdd", &json!({"name": "WorkDAV", "calendarHomes": ["https://dav.example.org/cal/"], "username": "ada"})).unwrap()
        ["id"]
        .as_u64()
        .unwrap();
    if let Ok(a) = s.mailbox.account_mut(dav_id)
        && let Some(dav) = a.dav.as_mut()
    {
        dav.collections.push(mailcraft_model::DavCollectionState {
            href: "https://dav.example.org/cal/work/".into(),
            read_only: false,
            ..Default::default()
        });
    }
    let dav_cal = s.mailbox.alloc_id();
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: dav_cal,
        name: "Work".into(),
        origin: mailcraft_model::Origin { account: dav_id, id: "https://dav.example.org/cal/work/".into(), ..Default::default() },
        ..Default::default()
    });
    s.view.in_calendar = dav_cal;
    s.mailbox.default_calendar_id = Some(dav_cal);

    assert!(super::calendar::only_read(&s, dav_cal));
    assert!(!super::calendar::only_read(&s, local_cal));
    assert_eq!(super::calendar::automatic_event_calendar(&s), local_cal);
    assert_eq!(super::calendar::default_event_calendar(&s), local_cal);

    s.dav_writes = true;
    assert!(!super::calendar::only_read(&s, dav_cal));
    assert_eq!(super::calendar::automatic_event_calendar(&s), dav_cal);
    assert_eq!(super::calendar::default_event_calendar(&s), dav_cal);
}

#[test]
fn account_add_replaces_placeholder_at_max_accounts_cap() {
    let mut s = Session::new(mailcraft_model::Mailbox::with_local_account("", ""));
    s.dav_enabled = true;
    assert!(s.mailbox.placeholder().is_some());
    while s.mailbox.accounts.len() < 50 {
        let n = s.mailbox.accounts.len();
        s.run("account.davAdd", &json!({"calendarHomes": ["https://dav.example.org/cal/"], "username": format!("u{n}")})).unwrap();
    }
    // 1 placeholder + 49 DAV = 50 accounts; adding a real mail account replaces the placeholder (still 50).
    assert!(s.run("account.add", &json!({"email": "ada@example.org", "incoming": {"host": "imap.example.org"}})).is_ok());
    assert_eq!(s.mailbox.accounts.len(), 50);
}

#[test]
fn folder_new_refuses_dav_and_folder_list_favorites_account_move_exclude_dav() {
    let mut s = Session::new(mailcraft_model::Mailbox::with_local_account("", ""));
    s.dav_enabled = true;
    let imap1 = s.mailbox.add_account(mailcraft_model::Account { kind: AccountKind::Imap, email: "a@example.org".into(), ..Default::default() });
    let imap2 = s.mailbox.add_account(mailcraft_model::Account { kind: AccountKind::Imap, email: "b@example.org".into(), ..Default::default() });
    let dav_id =
        s.run("account.davAdd", &json!({"name": "DAV", "calendarHomes": ["https://dav.example.org/cal/"], "username": "ada"})).unwrap()["id"]
            .as_u64()
            .unwrap();

    assert!(s.run("folder.new", &json!({"name": "Bad", "account": dav_id})).is_err());

    let listed = s.run("folder.list", &json!({})).unwrap();
    assert!(!listed["accounts"].as_array().unwrap().iter().any(|a| a["id"] == dav_id));

    let favs = s.run("view.favorites", &json!({})).unwrap();
    assert!(!favs["accounts"].as_array().unwrap().iter().any(|a| a["account"] == dav_id));

    let moved = s.run("account.move", &json!({"id": imap2, "before": imap1})).unwrap();
    let order = moved["order"].as_array().unwrap();
    assert!(!order.iter().any(|id| *id == dav_id));
}

#[test]
fn dav_off_cleans_orphaned_calendars_and_books_even_when_dav_is_none() {
    let mut s = Session::new(mailcraft_model::Mailbox::with_local_account("", ""));
    s.dav_enabled = true;
    let dav_id =
        s.mailbox.add_account(mailcraft_model::Account { kind: AccountKind::Dav, name: "BrokenDAV".into(), dav: None, ..Default::default() });
    let cal_id = s.mailbox.alloc_id();
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: cal_id,
        name: "OrphanCal".into(),
        origin: mailcraft_model::Origin { account: dav_id, id: "https://dav.example.org/cal/orphan/".into(), ..Default::default() },
        rights: mailcraft_model::Rights::Edit,
        ..Default::default()
    });
    let cf_id = s
        .mailbox
        .add_contact_folder(mailcraft_model::contact_sync::ContactFolder {
            id: 0,
            account: dav_id,
            remote: "https://dav.example.org/card/orphan/".into(),
            name: "OrphanBook".into(),
            writable: true,
            ..Default::default()
        })
        .unwrap();

    s.run("account.davOff", &json!({"id": dav_id})).unwrap();
    assert!(s.mailbox.account(dav_id).is_none());
    assert!(s.mailbox.contact_folder(cf_id).is_none());
    assert!(!s.mailbox.calendars.iter().any(|c| c.origin.account == dav_id));
}

#[test]
fn move_account_and_favorites_exclude_online_archives_and_dav() {
    let mut mb = mailcraft_model::Mailbox::default();
    let ex = mb.add_account(mailcraft_model::Account {
        kind: AccountKind::Microsoft,
        name: "Exchange A".into(),
        email: "a@example.com".into(),
        ..Default::default()
    });
    let arch = mb.add_account(mailcraft_model::Account {
        kind: AccountKind::Microsoft,
        name: "Archive of A".into(),
        email: "a@example.com".into(),
        archive_of: Some(ex),
        ..Default::default()
    });
    let imap = mb.add_account(mailcraft_model::Account {
        kind: AccountKind::Imap,
        name: "IMAP B".into(),
        email: "b@example.com".into(),
        ..Default::default()
    });
    let dav = mb.add_account(mailcraft_model::Account { kind: AccountKind::Dav, name: "DAV".into(), ..Default::default() });

    // Exchange A is already before IMAP B: move_account(ex, Some(imap)) must be a no-op.
    assert!(!mb.move_account(ex, Some(imap)).unwrap());
    // Moving Exchange A to the end must move it once and be idempotent on repeat.
    assert!(mb.move_account(ex, None).unwrap());
    assert!(!mb.move_account(ex, None).unwrap());

    let mut s = Session::new(mb);
    let fav = s.run("view.favorites", &json!({})).unwrap();
    let ids: Vec<u64> = fav["accounts"].as_array().unwrap().iter().filter_map(|a| a["account"].as_u64()).collect();
    assert_eq!(ids, vec![imap, ex]);
    assert!(!ids.contains(&arch));
    assert!(!ids.contains(&dav));
}

#[test]
fn mail_commands_refuse_dav_account() {
    let mut s = Session::new(mailcraft_model::Mailbox::with_local_account("user@example.com", "User"));
    let dav_id = s.mailbox.add_account(mailcraft_model::Account { kind: AccountKind::Dav, name: "DAV".into(), ..Default::default() });

    assert!(s.run("mail.new", &json!({"account": dav_id})).is_err());
    s.run("mail.new", &json!({})).unwrap();
    assert!(s.run("compose.set", &json!({"account": dav_id})).is_err());
    assert!(s.run("rules.add", &json!({"name": "R", "conditions": [{"type": "toMe"}], "actions": [{"type": "flag"}], "account": dav_id})).is_err());
    assert!(s.run("junk.list", &json!({"list": "safe", "account": dav_id})).is_err());
    assert!(s.run("signature.defaults", &json!({"account": dav_id})).is_err());
}

#[test]
fn kept_at_falls_back_to_dav_name_and_keeps_contacts_uses_contacts_in_dav() {
    let mut mb = mailcraft_model::Mailbox::with_local_account("user@example.com", "User");
    let dav_id = mb.add_account(mailcraft_model::Account {
        kind: AccountKind::Dav,
        name: "Nextcloud Work".into(),
        dav: Some(mailcraft_model::DavServer { contact_homes: vec!["https://dav.example.org/card/".into()], ..Default::default() }),
        ..Default::default()
    });
    let cf_id = mb
        .add_contact_folder(mailcraft_model::contact_sync::ContactFolder {
            id: 0,
            account: dav_id,
            remote: "https://dav.example.org/card/team/".into(),
            name: "Team".into(),
            owner: mailcraft_model::contact_sync::FolderOwner::Own,
            writable: true,
            ..Default::default()
        })
        .unwrap();
    let contact_id = mb.add_contact(mailcraft_model::Contact {
        display_name: "Ada".into(),
        origin: mailcraft_model::Origin { account: dav_id, ..Default::default() },
        folder: cf_id,
        ..Default::default()
    });

    let mut s = Session::new(mb);
    let got = s.run("people.get", &json!({"id": contact_id})).unwrap();
    assert_eq!(got["keptAt"].as_str(), Some("Nextcloud Work"));

    s.mailbox.account_mut(dav_id).unwrap().name.clear();
    let got_anon = s.run("people.get", &json!({"id": contact_id})).unwrap();
    assert_eq!(got_anon["keptAt"].as_str(), Some("CalDAV / CardDAV"));

    // Non-DAV account with empty email and empty name must keep the old "" fallback (not "CalDAV / CardDAV").
    let anon_non_dav = s.mailbox.add_account(mailcraft_model::Account { kind: AccountKind::Microsoft, ..Default::default() });
    s.mailbox.account_mut(anon_non_dav).unwrap().name.clear();
    let anon_contact = s.mailbox.add_contact(mailcraft_model::Contact {
        display_name: "Bob".into(),
        origin: mailcraft_model::Origin { account: anon_non_dav, ..Default::default() },
        ..Default::default()
    });
    let got_non_dav = s.run("people.get", &json!({"id": anon_contact})).unwrap();
    assert_eq!(got_non_dav["keptAt"].as_str(), Some(""));

    // An IMAP account with empty contact_homes must not be treated as keeping contacts in DAV
    // even if a stale collection entry has contacts: true.
    let imap_id = s.mailbox.add_account(mailcraft_model::Account {
        kind: AccountKind::Imap,
        email: "imap@example.org".into(),
        dav: Some(mailcraft_model::DavServer {
            collections: vec![mailcraft_model::DavCollectionState {
                href: "https://dav.example.org/cal/".into(),
                contacts: true,
                ..Default::default()
            }],
            ..Default::default()
        }),
        ..Default::default()
    });
    assert!(!crate::cmd::people::keeps_contacts(&s.mailbox, imap_id));
}

#[test]
fn account_remove_and_forget_clear_default_contact_folder_id_and_default_calendar_id() {
    let mut s = Session::new(mailcraft_model::Mailbox::with_local_account("local@example.org", "Local"));
    s.dav_enabled = true;
    let dav_id = s
        .run(
            "account.davAdd",
            &json!({
                "name": "Nextcloud",
                "calendarHomes": ["https://dav.example.org/cal/"],
                "contactHomes": ["https://dav.example.org/card/"],
                "username": "ada",
            }),
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let remote_cal = s.mailbox.alloc_id();
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: remote_cal,
        name: "Work".into(),
        origin: mailcraft_model::Origin { account: dav_id, id: "https://dav.example.org/cal/work/".into(), ..Default::default() },
        rights: mailcraft_model::Rights::Edit,
        ..Default::default()
    });
    let remote_folder = s
        .mailbox
        .add_contact_folder(mailcraft_model::contact_sync::ContactFolder {
            id: 0,
            account: dav_id,
            remote: "https://dav.example.org/card/book/".into(),
            name: "Book".into(),
            writable: true,
            ..Default::default()
        })
        .unwrap();

    s.run("calendar.setDefault", &json!({"calendar": remote_cal})).unwrap();
    s.run("contacts.setDefault", &json!({"folder": remote_folder})).unwrap();
    assert_eq!(s.mailbox.default_calendar_id, Some(remote_cal));
    assert_eq!(s.mailbox.default_contact_folder_id, Some(remote_folder));

    s.run("account.remove", &json!({"id": dav_id})).unwrap();
    assert_eq!(s.mailbox.default_contact_folder_id, None);
    assert_eq!(s.mailbox.default_calendar_id, None);

    // Also verify sync.forgetRemote clears defaults belonging to the forgotten account, while preserving local 0.
    let ms_id =
        s.mailbox.add_account(mailcraft_model::Account { kind: AccountKind::Microsoft, email: "ms@example.org".into(), ..Default::default() });
    let ms_cal = s.mailbox.alloc_id();
    s.mailbox.calendars.push(mailcraft_model::Calendar {
        id: ms_cal,
        name: "MS Cal".into(),
        origin: mailcraft_model::Origin { account: ms_id, id: "ms-cal".into(), ..Default::default() },
        rights: mailcraft_model::Rights::Edit,
        ..Default::default()
    });
    let ms_folder = s
        .mailbox
        .add_contact_folder(mailcraft_model::contact_sync::ContactFolder {
            id: 0,
            account: ms_id,
            remote: "ms-book".into(),
            name: "MS Book".into(),
            writable: true,
            ..Default::default()
        })
        .unwrap();
    s.run("calendar.setDefault", &json!({"calendar": ms_cal})).unwrap();
    s.run("contacts.setDefault", &json!({"folder": ms_folder})).unwrap();
    s.run("sync.forgetRemote", &json!({"account": ms_id})).unwrap();
    assert_eq!(s.mailbox.default_contact_folder_id, None);
    assert_eq!(s.mailbox.default_calendar_id, None);

    s.run("contacts.setDefault", &json!({"folder": 0})).unwrap();
    s.run("account.remove", &json!({"id": ms_id})).unwrap();
    assert_eq!(s.mailbox.default_contact_folder_id, Some(0));
}
