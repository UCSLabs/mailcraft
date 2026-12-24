// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Accounts over IMAP and SMTP with a password through the binding (#2804), against the fake
//! servers of `mailcraft-net` on this machine. Every address and password is invented, and nothing
//! here leaves the machine.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mailcraft_engine::Session;
use mailcraft_host::sync::SendReceive;
use mailcraft_model::provider::{Discovered, FoundServer, Via};
use mailcraft_model::{FolderKind, KeepOffline, Mailbox, Security, Server};
use mailcraft_net::fake::{Fake, FakeImap, FakeMailbox, FakeMessage, FakeSmtp, ImapWorld, SmtpWorld};
use serde_json::json;

use crate::fake_tests::{FakePlatform, block_on, now};
use crate::fetch_tests::{eventually, until};
use crate::limits::DownloadSettings;
use crate::mail_accounts::{MailAccountOutcome, MailLookup, MailSetup, ServerSecurity};
use crate::sync_tests::drain;
use crate::{Core, Event, FetchFailure, NetworkKind, OpenState};

const EMAIL: &str = "ada@example.org";
const PASSWORD: &str = "correct horse battery";
const DAY: i64 = 86_400;

/// The domains that were looked up (the tests' own stand-in for the look-up).
static LOOKED_UP: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What the look-up of `domain` finds, in a test's build.
pub(crate) fn discovered(domain: &str) -> Option<Discovered> {
    LOOKED_UP.lock().unwrap().push(domain.to_string());
    let found = |host: &str, port, security| Some(FoundServer { server: Server { host: host.into(), port, security }, via: Via::Srv });
    match domain {
        "lumen.example" => Some(Discovered {
            incoming: found("mail.lumen.example", 143, Security::StartTls),
            outgoing: found("smtp.hoster.example", 465, Security::Tls),
            ..Default::default()
        }),
        "hosted.example" => Some(Discovered { exchangers: vec!["hosted-example.mail.protection.outlook.com".into()], ..Default::default() }),
        _ => None,
    }
}

/// `at` with `between` the day, the month and the year: a message's date, or a server's.
fn date(at: i64, between: &str) -> String {
    let t = mailcraft_time::DateTime::from_timestamp(at, 0);
    let month = &mailcraft_time::month_name(t.date.month)[..3];
    format!("{:02}{between}{month}{between}{:04} {:02}:{:02}:{:02} +0000", t.date.day, t.date.year, t.hour, t.minute, t.second)
}

fn eml(subject: &str, at: i64, text: &str) -> String {
    let id = subject.to_lowercase().replace(' ', "-");
    let date = date(at, " ");
    format!(
        "From: Bob Lumen <bob@example.org>\r\nTo: Ada <{EMAIL}>\r\nSubject: {subject}\r\nDate: {date}\r\nMessage-ID: <{id}@example.org>\r\n\
         Content-Type: text/plain\r\n\r\n{text}\r\n"
    )
}

/// A message that arrived at `at`.
fn arrived(uid: u32, flags: &str, subject: &str, at: i64, text: &str) -> FakeMessage {
    let mut m = FakeMessage::new(uid, flags, eml(subject, at, text));
    m.internal_date = date(at, "-");
    m
}

/// A read one, larger than what a listing brings.
fn long(uid: u32, subject: &str, at: i64) -> FakeMessage {
    arrived(uid, "\\Seen", subject, at, &format!("{subject} begins. {}\r\nThe last line of it.", "word ".repeat(8_000)))
}

fn servers(messages: Vec<FakeMessage>) -> (FakeImap, FakeSmtp) {
    let imap = Fake::imap(ImapWorld {
        user: EMAIL.into(),
        password: PASSWORD.into(),
        uidplus: true,
        can_move: true,
        mailboxes: vec![
            FakeMailbox::new("INBOX", "", 11, messages),
            FakeMailbox::new("Sent", "\\Sent", 21, Vec::new()),
            FakeMailbox::new("Trash", "\\Trash", 31, Vec::new()),
        ],
        ..Default::default()
    });
    let smtp = Fake::smtp(SmtpWorld { user: EMAIL.into(), password: PASSWORD.into(), auth: true, ..Default::default() });
    (imap, smtp)
}

fn core() -> (Arc<Core>, Arc<FakePlatform>) {
    let platform = FakePlatform::new();
    let make = || {
        let mut s = Session::at(Mailbox::with_local_account("", ""), now(), 0);
        s.prefs.sync_minutes = 0;
        crate::limits::settle(&mut s, None);
        s
    };
    let core = Core::start_with(platform.clone(), make, SendReceive::with_runner(|_| panic!("Microsoft was asked"))).unwrap();
    core.sync.set_fetch_runner(crate::fetch::real_runner());
    (core, platform)
}

/// The form for `EMAIL`, pointed at the fake servers as an owner who types other servers would.
fn setup(core: &Core, imap: &FakeImap, smtp: &FakeSmtp) -> MailSetup {
    let MailLookup::Servers { mut setup } = block_on(core.find_mail_servers(EMAIL.into())).unwrap() else { panic!("no servers") };
    for (server, port) in [(&mut setup.incoming, imap.port), (&mut setup.outgoing, smtp.port)] {
        (server.host, server.port) = ("127.0.0.1".into(), port);
    }
    setup
}

fn add(core: &Core, setup: MailSetup, password: &str) -> MailAccountOutcome {
    block_on(core.add_mail_account(setup, "Ada Example".into(), password.into(), DownloadSettings::default())).unwrap()
}

fn added(core: &Core, imap: &FakeImap, smtp: &FakeSmtp) -> u64 {
    match add(core, setup(core, imap, smtp), PASSWORD) {
        MailAccountOutcome::Ready { account } => account,
        other => panic!("{other:?}"),
    }
}

fn round(core: &Core) -> Vec<Event> {
    assert!(block_on(core.sync_now()).unwrap().started);
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut all = Vec::new();
    while !all.iter().any(|e| matches!(e, Event::SyncFinished { .. })) {
        assert!(Instant::now() < deadline, "the round never ended: {all:?}");
        std::thread::sleep(Duration::from_millis(5));
        all.extend(drain(core));
    }
    all
}

fn run(core: &Core, command: &'static str, params: serde_json::Value) -> serde_json::Value {
    block_on(core.call(move |s| s.run(command, &params).map_err(crate::CoreError::from))).unwrap()
}

/// Each message of the folders of `kind`: subject, whether only its start is here.
fn listed(core: &Core, kind: FolderKind) -> Vec<(String, bool)> {
    let mut all: Vec<(String, bool)> = block_on(core.call(move |s| {
        let of = |m: &mailcraft_model::Message| s.mailbox.folder(m.folder).is_some_and(|f| f.kind == kind);
        Ok(s.mailbox.messages.values().filter(|m| of(m)).map(|m| (m.subject.clone(), m.unfetched)).collect())
    }))
    .unwrap();
    all.sort();
    all
}

fn id_of(core: &Core, subject: &'static str) -> u64 {
    block_on(core.call(move |s| Ok(s.mailbox.messages.values().find(|m| m.subject == subject).map(|m| m.id)))).unwrap().unwrap()
}

fn accounts(core: &Core) -> usize {
    block_on(core.call(|s| Ok(s.mailbox.accounts.iter().filter(|a| a.kind == mailcraft_model::AccountKind::Imap).count()))).unwrap()
}

/// The secrets kept but the index of their names.
fn secrets(platform: &FakePlatform) -> Vec<String> {
    let kept = platform.secrets.kept.lock().unwrap();
    kept.iter().filter(|(name, _)| !name.contains("index")).map(|(_, secret)| secret.clone()).collect()
}

#[test]
fn a_known_provider_needs_no_look_up_and_says_what_password_it_wants() {
    let (core, _) = core();
    for (email, service, host) in
        [("ada@yahoo.com", "Yahoo", "imap.mail.yahoo.com"), ("ada@icloud.com", "iCloud", "imap.mail.me.com"), ("ada@gmx.de", "GMX", "imap.gmx.net")]
    {
        let MailLookup::Servers { setup } = block_on(core.find_mail_servers(email.into())).unwrap() else { panic!("{email}") };
        assert_eq!((setup.service.as_str(), setup.incoming.host.as_str(), setup.found), (service, host, true));
        assert!(!setup.incoming.outside && !setup.outgoing.outside);
        let domain = email.split_once('@').unwrap().1;
        assert!(!LOOKED_UP.lock().unwrap().iter().any(|d| d == domain), "{email} was looked up");
    }
    let MailLookup::Servers { setup } = block_on(core.find_mail_servers("ada@yahoo.com".into())).unwrap() else { panic!() };
    assert!(setup.note.contains("app password"), "{}", setup.note);
}

#[test]
fn another_address_is_looked_up_by_its_domain_alone() {
    let (core, _) = core();
    let MailLookup::Servers { setup } = block_on(core.find_mail_servers(" ada.private@lumen.example ".into())).unwrap() else { panic!() };
    assert_eq!((setup.incoming.host.as_str(), setup.incoming.port, setup.incoming.security), ("mail.lumen.example", 143, ServerSecurity::StartTls));
    assert_eq!((setup.outgoing.host.as_str(), setup.outgoing.security), ("smtp.hoster.example", ServerSecurity::Tls));
    assert!(!setup.incoming.outside && setup.outgoing.outside && setup.found, "{setup:?}");
    assert!(LOOKED_UP.lock().unwrap().iter().all(|d| !d.contains("private") && !d.contains('@')));
    // Nothing found: a guess, said to be one.
    let MailLookup::Servers { setup } = block_on(core.find_mail_servers("ada@unknown.example".into())).unwrap() else { panic!() };
    assert!(!setup.found && setup.incoming.host.ends_with("unknown.example"), "{setup:?}");
    // Microsoft's: by the address, and by who has the domain's mail.
    for email in ["ada@outlook.com", "ada@hosted.example"] {
        assert_eq!(block_on(core.find_mail_servers(email.into())).unwrap(), MailLookup::Microsoft, "{email}");
    }
    for bad in ["", "ada", "@", "ada@", "\u{0}@\u{0}", "ada@exa mple.org"] {
        assert!(matches!(block_on(core.find_mail_servers(bad.into())).unwrap(), MailLookup::Refused { .. }), "{bad:?}");
    }
}

#[test]
fn an_account_brings_its_mail_sends_and_tells_the_server_what_changed() {
    let (imap, smtp) = servers(vec![arrived(1, "", "One", now() - DAY, "Hello"), arrived(2, "", "Two", now() - DAY, "Hi")]);
    let (core, platform) = core();
    let account = added(&core, &imap, &smtp);
    assert_eq!(secrets(&platform), [PASSWORD], "the password is in the secure store");
    let records = block_on(core.folders(0)).unwrap().accounts;
    assert!(records.iter().any(|a| a.id == account && a.kind == "imap" && a.password_sign_in && a.display_name == "Ada Example"), "{records:?}");
    let mut events = round(&core);
    assert_eq!(listed(&core, FolderKind::Inbox), [("One".to_string(), false), ("Two".to_string(), false)]);
    assert!(!events.iter().any(|e| matches!(e, Event::Notification { .. })), "a first download is not new mail");

    // New mail is told of.
    imap.world().mailboxes[0].messages.push(arrived(3, "", "Three", now(), "New"));
    events.extend(round(&core));
    let told = events.iter().any(|e| matches!(e, Event::Notification { notification } if notification.body == "Three"));
    assert!(told, "{events:?}");

    // Read here, flagged here, deleted here, written here.
    let (one, two) = (id_of(&core, "One"), id_of(&core, "Two"));
    run(&core, "mail.markRead", json!({"id": one}));
    run(&core, "mail.flag", json!({"id": one}));
    run(&core, "mail.delete", json!({"id": two}));
    run(&core, "mail.new", json!({"account": account, "to": "bob@example.org", "subject": "An answer", "body": "Yes"}));
    run(&core, "compose.send", json!({"confirmed": true}));
    events.extend(round(&core));
    assert_eq!(smtp.world().delivered.len(), 1);
    {
        let world = imap.world();
        let first = world.mailboxes[0].messages.iter().find(|m| m.uid == 1).unwrap();
        assert!(first.has("\\Seen") && first.has("\\Flagged"), "{}", first.flags);
        assert!(!world.mailboxes[0].uids().contains(&2));
        assert_eq!((world.mailboxes[1].messages.len(), world.mailboxes[2].messages.len()), (1, 1), "a copy in Sent, the deleted one in Trash");
    }
    events.extend(round(&core));
    assert_eq!(smtp.world().delivered.len(), 1, "sent once");
    // The password is in nothing the app is told, and in nothing the mailbox writes.
    assert!(!format!("{events:?}").contains(PASSWORD));
    let written = block_on(core.call(|s| Ok(serde_json::to_string(&s.mailbox).unwrap()))).unwrap();
    assert!(!written.contains(PASSWORD));
}

#[test]
fn a_set_up_that_does_not_come_to_its_end_keeps_nothing() {
    let (imap, smtp) = servers(Vec::new());
    let (core, platform) = core();
    let form = setup(&core, &imap, &smtp);
    let refused = add(&core, form.clone(), "a wrong one");
    assert!(matches!(&refused, MailAccountOutcome::PasswordRefused { reason } if !reason.contains("a wrong one")), "{refused:?}");
    // The outgoing server is asked too.
    smtp.world().password = "another".into();
    assert!(matches!(add(&core, form.clone(), PASSWORD), MailAccountOutcome::PasswordRefused { .. }));
    smtp.world().password = PASSWORD.into();
    // Nobody there.
    let mut nowhere = form.clone();
    nowhere.incoming.port = 1;
    assert!(matches!(add(&core, nowhere, PASSWORD), MailAccountOutcome::Failed { .. }));
    assert!(matches!(add(&core, form.clone(), ""), MailAccountOutcome::Failed { .. }));
    assert!(matches!(add(&core, form.clone(), &"x".repeat(5_000)), MailAccountOutcome::Failed { .. }));
    // A store that keeps nothing.
    platform.secrets.refuse.store(true, Ordering::Relaxed);
    assert!(matches!(add(&core, form.clone(), PASSWORD), MailAccountOutcome::Failed { .. }));
    platform.secrets.refuse.store(false, Ordering::Relaxed);
    assert_eq!((accounts(&core), secrets(&platform).len()), (0, 0));
    // And once it does, a second account of the same address is refused.
    assert!(matches!(add(&core, form.clone(), PASSWORD), MailAccountOutcome::Ready { .. }));
    assert!(matches!(add(&core, form, PASSWORD), MailAccountOutcome::Failed { .. }));
    assert!(matches!(block_on(core.find_mail_servers("ADA@example.org".into())).unwrap(), MailLookup::Refused { .. }));
    assert_eq!(accounts(&core), 1);
}

#[test]
fn a_server_that_is_not_encrypted_is_never_signed_in_to() {
    // (Anything but the fake servers' own address is TLS or STARTTLS.)
    let (imap, smtp) = servers(Vec::new());
    let (core, platform) = core();
    let mut form = setup(&core, &imap, &smtp);
    (form.incoming.host, form.incoming.security) = ("localhost".into(), ServerSecurity::StartTls);
    let answer = add(&core, form, PASSWORD);
    assert!(matches!(answer, MailAccountOutcome::Failed { .. }), "{answer:?}");
    assert!(!imap.world().log.iter().any(|line| line.contains("LOGIN") || line.contains("AUTHENTICATE")), "no sign-in without STARTTLS");
    assert_eq!((accounts(&core), secrets(&platform).len()), (0, 0));
}

#[test]
fn a_refused_password_is_forgotten_and_the_next_one_is_kept_once_the_servers_take_it() {
    let (imap, smtp) = servers(vec![arrived(1, "", "One", now(), "Hello")]);
    let (core, platform) = core();
    let account = added(&core, &imap, &smtp);
    imap.world().password = "changed since".into();
    smtp.world().password = "changed since".into();
    let events = round(&core);
    assert!(events.iter().any(|e| matches!(e, Event::SignInNeeded { account: a } if *a == account)), "{events:?}");
    assert_eq!(block_on(core.sync_status()).unwrap().needs_sign_in, [account]);
    assert!(secrets(&platform).is_empty(), "a refused password is not kept");

    let wrong = block_on(core.enter_password(account, PASSWORD.into())).unwrap();
    assert!(matches!(wrong, MailAccountOutcome::PasswordRefused { .. }), "{wrong:?}");
    assert!(secrets(&platform).is_empty());
    let right = block_on(core.enter_password(account, "changed since".into())).unwrap();
    assert_eq!(right, MailAccountOutcome::Ready { account });
    assert_eq!(secrets(&platform), ["changed since"]);
    assert!(block_on(core.sync_status()).unwrap().needs_sign_in.is_empty());
    round(&core);
    assert_eq!(listed(&core, FolderKind::Inbox).len(), 1);
}

#[test]
fn removing_the_account_and_forgetting_the_sign_ins_take_the_password() {
    let (imap, smtp) = servers(Vec::new());
    let (core, platform) = core();
    let account = added(&core, &imap, &smtp);
    block_on(core.remove_account(account)).unwrap();
    assert_eq!((accounts(&core), secrets(&platform).len()), (0, 0));

    let again = added(&core, &imap, &smtp);
    assert_eq!(secrets(&platform).len(), 1);
    block_on(core.forget_sign_ins()).unwrap();
    assert!(secrets(&platform).is_empty());
    let _ = drain(&core);
    let _ = round(&core);
    assert_eq!(block_on(core.sync_status()).unwrap().needs_sign_in, [again], "nothing to sign in with");
    // A store that won't let go of it says so; the account is gone all the same.
    assert!(matches!(block_on(core.enter_password(again, PASSWORD.into())).unwrap(), MailAccountOutcome::Ready { .. }));
    platform.secrets.stuck.store(true, Ordering::Relaxed);
    assert!(block_on(core.remove_account(again)).is_err());
    assert_eq!(accounts(&core), 0);
}

#[test]
fn mail_comes_as_headers_and_whole_when_it_is_opened_or_the_connection_is_free() {
    let (imap, smtp) = servers(vec![long(1, "Ancient", now() - 400 * DAY), long(2, "Recent", now() - 2 * DAY), long(3, "Yesterday", now() - DAY)]);
    let (core, platform) = core();
    added(&core, &imap, &smtp);
    round(&core);
    let start_only = |subject: &str| (subject.to_string(), true);
    assert_eq!(listed(&core, FolderKind::Inbox), [start_only("Ancient"), start_only("Recent"), start_only("Yesterday")]);

    // Opened: whole, on a connection that is paid by the byte.
    let ancient = id_of(&core, "Ancient");
    assert_eq!(block_on(core.open_message(ancient)).unwrap(), OpenState::Fetching);
    until(&core, |e| matches!(e, Event::MessageFetched { message } if *message == ancient));
    let text = block_on(core.call(move |s| Ok(s.mailbox.message(ancient).map(|m| m.body.text.clone())))).unwrap().unwrap();
    assert!(text.contains("The last line of it."));
    assert!(imap.world().mailboxes[0].messages.iter().all(|m| m.has("\\Seen")), "reading changed nothing");

    // The background brings what is recent once the connection isn't.
    *platform.net.lock().unwrap() = NetworkKind::Online { metered: false, data_saving: false };
    round(&core);
    eventually("the recent mail is whole", || {
        core.enqueue_tick();
        listed(&core, FolderKind::Inbox).iter().all(|(_, start)| !start)
    });
}

#[test]
fn a_password_refused_while_a_message_is_fetched_is_asked_for_again() {
    let (imap, smtp) = servers(vec![long(1, "Recent", now() - DAY)]);
    let (core, platform) = core();
    let account = added(&core, &imap, &smtp);
    round(&core);
    imap.world().password = "changed since".into();
    let recent = id_of(&core, "Recent");
    assert_eq!(block_on(core.open_message(recent)).unwrap(), OpenState::Fetching);
    let events = until(&core, |e| matches!(e, Event::FetchFailed { reason: FetchFailure::SignInNeeded, .. }));
    assert!(events.iter().any(|e| matches!(e, Event::SignInNeeded { account: a } if *a == account)), "{events:?}");
    assert!(secrets(&platform).is_empty());
}

#[test]
fn keeping_within_the_phones_limits_takes_nothing_off_the_server_and_brings_nothing_down_again() {
    let (imap, smtp) = servers(vec![long(1, "Ancient", now() - 400 * DAY), long(2, "Recent", now() - 2 * DAY), long(3, "Yesterday", now() - DAY)]);
    let (core, _) = core();
    let account = added(&core, &imap, &smtp);
    round(&core);
    // Everything whole, and "Ancient" flagged here without a word to the server yet.
    for subject in ["Ancient", "Recent", "Yesterday"] {
        let id = id_of(&core, subject);
        block_on(core.open_message(id)).unwrap();
        until(&core, |e| matches!(e, Event::MessageFetched { message } if *message == id));
    }
    // The phone was closed since: what was opened isn't kept for it any more.
    fn reopened(s: &mut Session) {
        *s = Session::at(s.mailbox.clone(), now(), 0);
        s.prefs.sync_minutes = 0;
    }
    let ancient = id_of(&core, "Ancient");
    run(&core, "mail.flag", json!({"id": ancient}));
    let trim = |s: &mut Session| {
        reopened(s);
        s.run("account.trimDevice", &json!({})).map_err(crate::CoreError::from)
    };
    block_on(core.call(trim)).unwrap();
    assert!(!listed(&core, FolderKind::Inbox)[0].1, "one with a change the server hasn't heard of stays as it is");
    round(&core);
    block_on(core.call(trim)).unwrap();
    // Older than the window: its headers stay; the rest is whole.
    let after = [("Ancient".to_string(), true), ("Recent".to_string(), false), ("Yesterday".to_string(), false)];
    assert_eq!(listed(&core, FolderKind::Inbox), after);
    assert_eq!(block_on(core.call(move |s| Ok(s.mailbox.keep_offline_of(account)))).unwrap(), KeepOffline::Month1);

    // Past a cap the oldest leaves the phone: not the server, and it doesn't come again.
    block_on(core.call(|s| {
        reopened(s);
        if let Some(limits) = s.mailbox.device_limits.as_mut() {
            limits.messages = 2_000;
        }
        // (The least the cap can be is 2,000: as many local ones as leave room for two.)
        let folder = s.mailbox.accounts.first().and_then(|a| s.mailbox.folder_of_kind(a.id, FolderKind::Inbox)).unwrap();
        for _ in 0..1_998 {
            s.mailbox.add_message(mailcraft_model::Message { folder, received: now(), ..Default::default() }).unwrap();
        }
        s.run("account.trimDevice", &json!({})).map_err(crate::CoreError::from)
    }))
    .unwrap();
    let left = |core: &Core| listed(core, FolderKind::Inbox).into_iter().map(|(subject, _)| subject).filter(|s| !s.is_empty()).collect::<Vec<_>>();
    assert_eq!(left(&core), ["Recent", "Yesterday"]);
    let downloads = |imap: &FakeImap| imap.world().log.iter().filter(|line| line.contains("BODY.PEEK[")).count();
    let before = downloads(&imap);
    round(&core);
    assert_eq!(left(&core), ["Recent", "Yesterday"]);
    assert_eq!(downloads(&imap), before);
    assert_eq!(imap.world().mailboxes[0].uids(), [1, 2, 3], "the server has them all");
}

#[test]
fn a_rule_that_reads_the_text_waits_until_the_message_is_here_whole() {
    let (imap, smtp) = servers(vec![arrived(1, "", "First", now() - DAY, "Hello")]);
    let (core, platform) = core();
    added(&core, &imap, &smtp);
    round(&core);
    run(
        &core,
        "rules.add",
        json!({"name": "Last lines", "server": false, "conditions": [{"type": "bodyContains", "value": "the last line of it"}], "actions": [{"type": "markRead"}]}),
    );
    let mut late = long(2, "Late", now());
    late.flags = String::new();
    imap.world().mailboxes[0].messages.push(late);
    round(&core);
    let read = |core: &Core| block_on(core.call(|s| Ok(s.mailbox.messages.values().any(|m| m.subject == "Late" && m.read)))).unwrap();
    assert!(!read(&core), "its end isn't here yet");
    *platform.net.lock().unwrap() = NetworkKind::Online { metered: false, data_saving: false };
    eventually("the rule read all of it", || {
        core.enqueue_tick();
        read(&core)
    });
}
