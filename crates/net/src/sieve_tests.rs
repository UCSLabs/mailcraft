// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Sieve scripts through ManageSieve, against the fake server.

use std::time::{Duration, Instant};

use mailcraft_model::{Account, AccountKind, OAuth, OAuthProvider, Security, Server};

use crate::NetError;
use crate::fake::Fake;
use crate::fake_sieve::{FakeSieve, Opening, SieveWorld};
use crate::sieve::{Checked, LooksLike, Reach, check, check_with, read_with};
use crate::sieve::{OwnChange, OwnWritten, write_own};
use crate::sieve::{PORT, ScriptChange, SieveError, SieveState, Written, deactivate, digest, read, server_for, write};
use crate::transport::Patience;

const PASSWORD: &str = "correct horse";
const TOKEN: &str = "tok.en-42";
const OURS: &str = "require \"vacation\";\r\nvacation :days 1 \"I am away.\";\r\n";

fn world() -> SieveWorld {
    SieveWorld { user: "ada".into(), password: PASSWORD.into(), ..Default::default() }
}

/// An IMAP account whose server is on this computer, and the fake's address next to it.
fn account(fake: &FakeSieve) -> (Account, Server) {
    let account = Account {
        id: 7,
        email: "ada@example.org".into(),
        kind: AccountKind::Imap,
        incoming: Some(Server { host: "127.0.0.1".into(), port: 1, security: Security::None }),
        username: "ada".into(),
        ..Default::default()
    };
    let server = Server { host: "127.0.0.1".into(), port: fake.port, security: Security::None };
    (account, server)
}

/// A change of MailCraft's script to `text`, MailCraft having last written the digest `last_written`.
fn change<'a>(text: &'a str, last_written: Option<&'a str>) -> ScriptChange<'a> {
    ScriptChange { name: "mailcraft", text, last_written, activate: true, deactivate: false }
}

#[test]
fn a_digest_is_sha256_in_hex() {
    assert_eq!(digest(""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
    assert_eq!(digest("keep;").len(), 64);
}

#[test]
fn the_server_is_the_imap_host_on_port_4190_with_starttls() {
    let mut account =
        Account { incoming: Some(Server { host: " mail.example.org ".into(), port: 993, security: Security::Tls }), ..Default::default() };
    assert_eq!(server_for(&account).unwrap(), Server { host: "mail.example.org".into(), port: PORT, security: Security::StartTls });
    account.incoming = Some(Server { host: "mail.example.org".into(), port: 143, security: Security::StartTls });
    assert_eq!(server_for(&account).unwrap().security, Security::StartTls);
    // Unencrypted only where IMAP is unencrypted on this computer.
    account.incoming = Some(Server { host: "127.0.0.1".into(), port: 143, security: Security::None });
    assert_eq!(server_for(&account).unwrap().security, Security::None);
    account.incoming = Some(Server { host: "mail.example.org".into(), port: 143, security: Security::None });
    assert_eq!(server_for(&account).unwrap().security, Security::StartTls);
    account.incoming = None;
    assert!(matches!(server_for(&account), Err(NetError::Config(_))));
    // The host and port the owner named; plain only where both are on this computer.
    account.incoming = Some(Server { host: "mail.example.org".into(), port: 993, security: Security::Tls });
    account.sieve_host = "sieve.example.org".into();
    account.sieve_port = 2000;
    assert_eq!(server_for(&account).unwrap(), Server { host: "sieve.example.org".into(), port: 2000, security: Security::StartTls });
    account.incoming = Some(Server { host: "127.0.0.1".into(), port: 143, security: Security::None });
    assert_eq!(server_for(&account).unwrap().security, Security::StartTls);
    account.sieve_host = "localhost".into();
    assert_eq!(server_for(&account).unwrap().security, Security::None);
    // Port 0 means ManageSieve's own.
    assert_eq!(
        crate::transport::port(&Server { host: "x".into(), port: 0, security: Security::StartTls }, crate::transport::Service::ManageSieve),
        PORT
    );
}

#[test]
fn reading_signs_in_and_brings_the_scripts_and_the_one_asked_for() {
    let fake = Fake::sieve(SieveWorld {
        scripts: vec![("mine".into(), "keep;".into()), ("mailcraft".into(), OURS.into())],
        active: Some("mailcraft".into()),
        ..world()
    });
    let (account, server) = account(&fake);
    let state = read(&account, &server, PASSWORD, "mailcraft").unwrap();
    assert_eq!(state.script.as_deref(), Some(OURS));
    assert_eq!(state.active(), Some("mailcraft"));
    assert_eq!(state.active_script, None);
    assert_eq!(state.scripts.len(), 2);
    assert!(state.has_extension("vacation") && state.has_extension("date"));
    assert_eq!(state.implementation, "Fake Sieve");
    // A script that isn't there is not asked for; the active one, another's, is read to be shown.
    let state = read(&account, &server, PASSWORD, "other").unwrap();
    assert_eq!(state.script, None);
    assert_eq!(state.active_script, Some(("mailcraft".to_string(), OURS.to_string())));
    let world = fake.world();
    assert_eq!(world.sign_ins, 2);
    assert_eq!(world.log.iter().filter(|l| l.starts_with("GETSCRIPT")).count(), 2);
    // Nothing of the scripts is in debug output.
    assert!(!format!("{state:?}").contains("mine"));
}

#[test]
fn a_first_write_makes_the_script_and_makes_it_active() {
    let fake = Fake::sieve(world());
    let (account, server) = account(&fake);
    let written = write(&account, &server, PASSWORD, &change(OURS, None)).unwrap();
    assert_eq!(written, Written::Done { active: true, warnings: None });
    let world = fake.world();
    assert_eq!(world.script("mailcraft"), Some(OURS));
    assert_eq!(world.active.as_deref(), Some("mailcraft"));
}

#[test]
fn a_script_mailcraft_wrote_is_written_over_and_stays_active() {
    let fake = Fake::sieve(SieveWorld { scripts: vec![("mailcraft".into(), OURS.into())], active: Some("mailcraft".into()), ..world() });
    let (account, server) = account(&fake);
    let new = "require \"vacation\";\r\nvacation \"Back on Monday.\";\r\n";
    let ours = digest(OURS);
    assert_eq!(write(&account, &server, PASSWORD, &change(new, Some(&ours))).unwrap(), Written::Done { active: true, warnings: None });
    assert_eq!(fake.world().script("mailcraft"), Some(new));
    // Writing what is there already writes nothing.
    assert_eq!(write(&account, &server, PASSWORD, &change(new, Some(&ours))).unwrap(), Written::Done { active: true, warnings: None });
    assert_eq!(fake.world().log.iter().filter(|l| l.starts_with("PUTSCRIPT")).count(), 1);
}

#[test]
fn a_script_changed_elsewhere_is_never_written_over() {
    let theirs = "require \"fileinto\";\r\nfileinto \"Lists\";\r\n";
    let fake = Fake::sieve(SieveWorld { scripts: vec![("mailcraft".into(), theirs.into())], active: Some("mailcraft".into()), ..world() });
    let (account, server) = account(&fake);
    // Changed since MailCraft wrote it.
    let written = write(&account, &server, PASSWORD, &change(OURS, Some(&digest("keep;")))).unwrap();
    assert_eq!(written, Written::ChangedElsewhere { now: Some(theirs.into()) });
    // The text itself where the digest should be is no digest of it.
    let written = write(&account, &server, PASSWORD, &change(OURS, Some(theirs))).unwrap();
    assert_eq!(written, Written::ChangedElsewhere { now: Some(theirs.into()) });
    // Made by somebody else before MailCraft ever wrote one.
    let written = write(&account, &server, PASSWORD, &change(OURS, None)).unwrap();
    assert_eq!(written, Written::ChangedElsewhere { now: Some(theirs.into()) });
    let world = fake.world();
    assert_eq!(world.script("mailcraft"), Some(theirs));
    assert!(!world.heard("PUTSCRIPT") && !world.heard("SETACTIVE"));
}

#[test]
fn a_script_removed_elsewhere_is_not_brought_back_unasked() {
    let fake = Fake::sieve(world());
    let (account, server) = account(&fake);
    assert_eq!(write(&account, &server, PASSWORD, &change(OURS, Some(&digest("keep;")))).unwrap(), Written::ChangedElsewhere { now: None });
    assert!(fake.world().scripts.is_empty());
}

#[test]
fn the_owners_active_script_stays_active() {
    let fake = Fake::sieve(SieveWorld { scripts: vec![("roundcube".into(), "keep;".into())], active: Some("roundcube".into()), ..world() });
    let (account, server) = account(&fake);
    let written = write(&account, &server, PASSWORD, &change(OURS, None)).unwrap();
    assert_eq!(written, Written::AnotherActive { active: "roundcube".into(), warnings: None });
    let world = fake.world();
    assert_eq!(world.active.as_deref(), Some("roundcube"));
    assert_eq!(world.script("mailcraft"), Some(OURS));
    assert!(!world.heard("SETACTIVE"));
    drop(world);
    // Asked to stop: the owner's script is not touched.
    assert!(!deactivate(&account, &server, PASSWORD, "mailcraft").unwrap());
    assert_eq!(fake.world().active.as_deref(), Some("roundcube"));
}

#[test]
fn a_script_not_to_be_activated_is_only_written() {
    let fake = Fake::sieve(world());
    let (account, server) = account(&fake);
    let written = write(&account, &server, PASSWORD, &ScriptChange { activate: false, ..change(OURS, None) }).unwrap();
    assert_eq!(written, Written::Done { active: false, warnings: None });
    assert_eq!(fake.world().active, None);
}

/// The replies turned off (#2107): MailCraft's script is written and, being the active one,
/// switched off, so that a server's default script runs again; it stays on the server. Not the
/// active one, nothing is switched off: the owner's own script goes on running.
#[test]
fn a_script_that_runs_nothing_is_written_and_no_longer_active() {
    const OFF: &str = "# Automatic replies are off.\r\n";
    /// Writes [`OFF`] over the script MailCraft last wrote as `last`, to run nothing.
    fn write_off(fake: &FakeSieve, last: &str) -> Written {
        let (a, server) = account(fake);
        write(&a, &server, PASSWORD, &ScriptChange { activate: false, deactivate: true, ..change(OFF, Some(last)) }).unwrap()
    }
    let last = digest(OURS);
    let fake = Fake::sieve(SieveWorld { scripts: vec![("mailcraft".into(), OURS.into())], active: Some("mailcraft".into()), ..world() });
    assert_eq!(write_off(&fake, &last), Written::Done { active: false, warnings: None });
    // (One look at the world at a time: it is behind a lock.)
    let state = |fake: &FakeSieve| {
        let world = fake.world();
        (world.active.clone(), world.script("mailcraft").map(str::to_owned))
    };
    assert_eq!(state(&fake), (None, Some(OFF.to_owned())));
    // Written again as it is, with nothing active: nothing more is asked of the server.
    assert_eq!(write_off(&fake, &digest(OFF)), Written::Done { active: false, warnings: None });
    assert_eq!(fake.world().active, None);

    let scripts = vec![("mailcraft".into(), OURS.into()), ("roundcube".into(), "keep;\r\n".into())];
    let fake = Fake::sieve(SieveWorld { scripts, active: Some("roundcube".into()), ..world() });
    assert_eq!(write_off(&fake, &last), Written::Done { active: false, warnings: None });
    assert_eq!(state(&fake), (Some("roundcube".to_owned()), Some(OFF.to_owned())));
    assert!(!fake.world().heard("SETACTIVE"));
    // One changed elsewhere is neither written nor switched off.
    let fake = Fake::sieve(SieveWorld { scripts: vec![("mailcraft".into(), "keep;\r\n".into())], active: Some("mailcraft".into()), ..world() });
    assert!(matches!(write_off(&fake, &last), Written::ChangedElsewhere { .. }));
    assert_eq!(fake.world().active.as_deref(), Some("mailcraft"));
}

#[test]
fn deactivating_stops_only_mailcrafts_own_script() {
    let fake = Fake::sieve(SieveWorld { scripts: vec![("mailcraft".into(), OURS.into())], active: Some("mailcraft".into()), ..world() });
    let (account, server) = account(&fake);
    assert!(deactivate(&account, &server, PASSWORD, "mailcraft").unwrap());
    let world = fake.world();
    assert_eq!(world.active, None);
    assert_eq!(world.script("mailcraft"), Some(OURS));
}

#[test]
fn a_script_the_server_refuses_changes_nothing() {
    let fake = Fake::sieve(SieveWorld { refuse_scripts_with: Some("bogus".into()), ..world() });
    let (account, server) = account(&fake);
    let err = write(&account, &server, PASSWORD, &change("bogus;", None)).unwrap_err();
    assert!(
        matches!(&err, SieveError::Net(NetError::Proto(mailcraft_proto::ProtoError::Rejected(why))) if why.to_string().contains("unknown command")),
        "{err:?}"
    );
    let world = fake.world();
    assert!(world.scripts.is_empty() && world.active.is_none());
}

#[test]
fn a_wrong_password_is_a_refused_sign_in_that_doesnt_repeat_it() {
    let fake = Fake::sieve(world());
    let (account, server) = account(&fake);
    let err = read(&account, &server, "wrong horse battery", "mailcraft").unwrap_err();
    assert!(err.is_refused_sign_in(), "{err:?}");
    assert!(!err.to_string().contains("wrong horse"), "{err}");
}

#[test]
fn an_account_with_a_token_signs_in_with_oauthbearer() {
    let fake = Fake::sieve(SieveWorld { user: "ada@example.org".into(), token: TOKEN.into(), ..world() });
    let (mut account, server) = account(&fake);
    account.username.clear();
    account.oauth = Some(OAuth { provider: OAuthProvider::Microsoft, ..Default::default() });
    read(&account, &server, TOKEN, "mailcraft").unwrap();
    assert!(fake.world().heard("AUTHENTICATE \"OAUTHBEARER\""));
    let err = read(&account, &server, "expired", "mailcraft").unwrap_err();
    assert!(err.is_refused_sign_in(), "{err:?}");
    // No token: no connection.
    let before = fake.world().connections;
    assert!(matches!(read(&account, &server, "", "mailcraft"), Err(SieveError::Net(NetError::Config(_)))));
    assert_eq!(fake.world().connections, before);
}

#[test]
fn a_google_token_never_goes_to_another_server() {
    let fake = Fake::sieve(SieveWorld { user: "ada@example.org".into(), token: TOKEN.into(), ..world() });
    let (mut account, mut server) = account(&fake);
    account.oauth = Some(OAuth { provider: OAuthProvider::Google, ..Default::default() });
    // (The tests let Google's token go to 127.0.0.1 alone; `localhost` stands for any other server.)
    account.incoming = Some(Server { host: "localhost".into(), port: 1, security: Security::None });
    server.host = "localhost".into();
    assert!(matches!(read(&account, &server, TOKEN, "mailcraft"), Err(SieveError::Net(NetError::Config(_)))));
    assert_eq!(fake.world().connections, 0);
}

#[test]
fn the_sign_in_never_goes_to_a_host_other_than_the_mail_servers() {
    let fake = Fake::sieve(world());
    let (mut account, server) = account(&fake);
    account.incoming = Some(Server { host: "localhost".into(), port: 1, security: Security::None });
    for result in [
        read(&account, &server, PASSWORD, "mailcraft").map(|_| ()),
        write(&account, &server, PASSWORD, &change(OURS, None)).map(|_| ()),
        deactivate(&account, &server, PASSWORD, "mailcraft").map(|_| ()),
    ] {
        assert!(matches!(result, Err(SieveError::Net(NetError::Config(_)))), "{result:?}");
    }
    account.incoming = None;
    assert!(matches!(read(&account, &server, PASSWORD, "mailcraft"), Err(SieveError::Net(NetError::Config(_)))));
    assert_eq!(fake.world().connections, 0);
    // A host the owner named in Account Settings is one the sign-in may go to.
    account.incoming = Some(Server { host: "localhost".into(), port: 1, security: Security::None });
    account.sieve_host = "127.0.0.1".into();
    read(&account, &server, PASSWORD, "mailcraft").unwrap();
    account.sieve_host.clear();
    // The same host however it is written.
    account.incoming = Some(Server { host: "[127.0.0.1].".into(), port: 1, security: Security::None });
    read(&account, &server, PASSWORD, "mailcraft").unwrap();
}

#[test]
fn without_starttls_on_offer_nothing_is_sent_in_the_clear() {
    let fake = Fake::sieve(world());
    let (account, mut server) = account(&fake);
    server.security = Security::StartTls;
    let err = read(&account, &server, PASSWORD, "mailcraft").unwrap_err();
    let at = format!("127.0.0.1:{}", fake.port);
    assert!(matches!(&err, SieveError::Reach(Reach::NoStartTls { at: there }) if *there == at), "{err:?}");
    assert!(err.to_string().contains(&at) && err.to_string().contains("STARTTLS"), "{err}");
    assert!(!fake.world().heard("AUTHENTICATE"));
}

#[test]
fn starttls_comes_before_the_sign_in() {
    let fake = Fake::sieve(SieveWorld { offer_starttls: true, ..world() });
    let (account, mut server) = account(&fake);
    server.security = Security::StartTls;
    // The fake's "handshake" is none: the connection fails before anything of the owner's goes.
    let err = read(&account, &server, PASSWORD, "mailcraft").unwrap_err();
    assert!(matches!(&err, SieveError::Reach(Reach::Tls { at, .. }) if *at == format!("127.0.0.1:{}", fake.port)), "{err:?}");
    let world = fake.world();
    assert!(world.heard("STARTTLS") && !world.heard("AUTHENTICATE"));
}

#[test]
fn a_referral_to_another_server_is_not_followed() {
    let fake = Fake::sieve(SieveWorld { referral: true, ..world() });
    let (account, server) = account(&fake);
    let err = read(&account, &server, PASSWORD, "mailcraft").unwrap_err();
    assert!(matches!(&err, SieveError::Net(NetError::Proto(mailcraft_proto::ProtoError::Rejected(_)))), "{err:?}");
    assert!(!err.to_string().contains("elsewhere"));
    assert_eq!(fake.world().connections, 1);
}

/// Patience of a fraction of a second for the greeting: the tests of silent servers are quick.
fn hurried() -> Patience {
    Patience { io: Duration::from_millis(300), ..Patience::default() }
}

/// What reading the scripts of a fake server that begins as `opening` says comes to, quickly,
/// and where it is.
fn opened_by(opening: Opening, security: Security) -> (SieveError, String, FakeSieve) {
    let fake = Fake::sieve(SieveWorld { opening, ..world() });
    let (account, mut server) = account(&fake);
    server.security = security;
    let started = Instant::now();
    let err = read_with(&account, &server, PASSWORD, "mailcraft", &hurried(), None).unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    // Whatever it was, nothing of the owner's went there, nor is it said: the first connection
    // was sent nothing at all, and a second one (to tell a silent server) only a TLS hello.
    let world = fake.world();
    assert!(!world.heard("AUTHENTICATE"));
    let mut sent: Vec<(usize, Vec<u8>)> = Vec::new();
    for (n, bytes) in &world.unheard {
        match sent.iter_mut().find(|(m, _)| m == n) {
            Some((_, all)) => all.extend(bytes),
            None => sent.push((*n, bytes.clone())),
        }
    }
    assert!(sent.iter().all(|(n, _)| *n == 1 || *n == 2), "{:?}", world.unheard);
    assert!(!sent.iter().any(|(n, _)| *n == 1), "the first connection was sent {sent:?}");
    if let Some((_, hello)) = sent.iter().find(|(n, _)| *n == 2) {
        assert!(matches!(hello.as_slice(), [0x16, 0x03, ..]), "{hello:?}");
        assert!(!hello.windows(PASSWORD.len()).any(|w| w == PASSWORD.as_bytes()));
    }
    drop(world);
    assert!(!err.to_string().contains(PASSWORD), "{err}");
    (err, format!("127.0.0.1:{}", fake.port), fake)
}

#[test]
fn a_closed_port_is_where_nothing_answers() {
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let account = Account {
        email: "ada@example.org".into(),
        kind: AccountKind::Imap,
        incoming: Some(Server { host: "127.0.0.1".into(), port: 1, security: Security::None }),
        username: "ada".into(),
        ..Default::default()
    };
    let server = Server { host: "127.0.0.1".into(), port, security: Security::None };
    let err = read(&account, &server, PASSWORD, "mailcraft").unwrap_err();
    let at = format!("127.0.0.1:{port}");
    assert!(matches!(&err, SieveError::Reach(Reach::NoAnswer { at: there, .. }) if *there == at), "{err:?}");
    assert!(err.to_string().starts_with(&format!("nothing answers at {at} (")), "{err}");
    let SieveError::Reach(reach) = &err else { panic!("{err:?}") };
    assert!(reach.advice().to_string().contains("Sieve server (Automatic Replies)"));
}

#[test]
fn a_server_that_says_nothing_is_said_to_say_nothing() {
    for security in [Security::None, Security::StartTls] {
        let (err, at, fake) = opened_by(Opening::Silent, security);
        assert!(matches!(&err, SieveError::Reach(Reach::Silent { at: there, tls: false }) if *there == at), "{err:?}");
        assert_eq!(err.to_string(), format!("MailCraft connected to {at}, but the server said nothing"));
        let SieveError::Reach(reach) = &err else { panic!("{err:?}") };
        assert!(reach.advice().to_string().contains("ssl = yes") && reach.advice().to_string().contains("proxy"));
        // A TLS hello was the one thing sent, on a connection of its own; nothing went on the first.
        assert_eq!(fake.world().connections, 2);
        assert!(fake.world().log.is_empty());
        hello_reached_the_second_connection(&fake);
    }
}

#[test]
fn a_port_that_expects_encryption_from_the_start_is_named() {
    // Dovecot's `ssl = yes` on the sieve listener: silent until a TLS hello comes.
    let (err, at, fake) = opened_by(Opening::ImplicitTls, Security::StartTls);
    assert!(matches!(&err, SieveError::Reach(Reach::Silent { at: there, tls: true }) if *there == at), "{err:?}");
    assert!(err.to_string().contains("expects an encrypted connection from the start"), "{err}");
    let SieveError::Reach(reach) = &err else { panic!("{err:?}") };
    assert!(reach.advice().to_string().contains("ssl = no"));
    assert_eq!(fake.world().connections, 2);
    hello_reached_the_second_connection(&fake);
}

/// The TLS hello on a connection of its own is only for a server that says nothing (#2058): one
/// that greets, as a working Dovecot does, is read, written and checked on one connection each,
/// and no hello is sent.
#[test]
fn a_server_that_greets_gets_no_second_connection_and_no_tls_hello() {
    let fake = Fake::sieve(world());
    let (account, server) = account(&fake);
    read(&account, &server, PASSWORD, "mailcraft").unwrap();
    assert_eq!(fake.world().connections, 1);
    write(&account, &server, PASSWORD, &change(OURS, None)).unwrap();
    assert_eq!(fake.world().connections, 2);
    check(&account, &server, PASSWORD, OURS).unwrap();
    let world = fake.world();
    assert_eq!(world.connections, 3);
    assert!(world.heard("AUTHENTICATE"));
    // (Only a connection that wasn't greeted keeps what it was sent unheard: none was.)
    assert!(world.unheard.is_empty(), "{:?}", world.unheard);
}

/// The second connection to a silent server got a TLS hello: waited for (the fake keeps what it
/// received on its own thread), not taken for granted.
fn hello_reached_the_second_connection(fake: &FakeSieve) {
    let started = Instant::now();
    loop {
        let sent: Vec<u8> = fake.world().unheard.iter().filter(|(n, _)| *n == 2).flat_map(|(_, b)| b.clone()).collect();
        if sent.len() >= 2 {
            assert!(matches!(sent.as_slice(), [0x16, 0x03, ..]), "{sent:?}");
            return;
        }
        assert!(started.elapsed() < Duration::from_secs(10), "no hello reached the second connection: {sent:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn something_else_answering_is_said_to_be_something_else() {
    for (banner, looks_like) in [
        (&b"* OK [CAPABILITY IMAP4rev1 STARTTLS] Dovecot ready.\r\n"[..], Some(LooksLike::Imap)),
        (b"220 mail.example.org ESMTP\r\n", Some(LooksLike::Smtp)),
        (b"+OK POP3 ready\r\n", Some(LooksLike::Pop3)),
        (b"SSH-2.0-OpenSSH_9.6\r\n", Some(LooksLike::Ssh)),
        (b"\x16\x03\x03\x00\x05hello", Some(LooksLike::Tls)),
        (b"\x00\x01garbage that is no protocol\r\n", None),
        (b"(((\r\n", None),
    ] {
        let (err, at, fake) = opened_by(Opening::Says(banner.to_vec()), Security::StartTls);
        assert!(
            matches!(&err, SieveError::Reach(Reach::NotManageSieve { at: there, looks_like: l }) if *there == at && *l == looks_like),
            "{banner:?}: {err:?}"
        );
        let said = err.to_string();
        assert!(said.starts_with(&format!("something answers at {at}, but it isn't a ManageSieve server")), "{said}");
        // What it sent is never repeated.
        assert!(!said.contains("Dovecot") && !said.contains("garbage") && !said.contains("OpenSSH"), "{said}");
        assert_eq!(fake.world().connections, 1);
    }
    let (err, ..) = opened_by(Opening::Says(b"* OK IMAP4rev1\r\n".to_vec()), Security::StartTls);
    assert!(err.to_string().ends_with("it looks like an IMAP server"), "{err}");
}

#[test]
fn a_server_that_hangs_up_at_once_is_said_to() {
    let (err, at, _fake) = opened_by(Opening::Closes, Security::StartTls);
    assert!(matches!(&err, SieveError::Reach(Reach::Closed { at: there }) if *there == at), "{err:?}");
    assert_eq!(err.to_string(), format!("{at} closed the connection without a word"));
}

#[test]
fn a_managesieve_server_that_greets_with_a_refusal_is_its_own_trouble() {
    let (err, ..) = opened_by(Opening::Says(b"NO \"Too many connections.\"\r\n".to_vec()), Security::StartTls);
    assert!(matches!(&err, SieveError::Net(NetError::Proto(mailcraft_proto::ProtoError::Protocol(_)))), "{err:?}");
    assert!(err.to_string().contains("Too many connections"), "{err}");
}

#[test]
fn what_answered_is_known_by_its_first_words_alone() {
    assert_eq!(LooksLike::of(b"* PREAUTH"), Some(LooksLike::Imap));
    assert_eq!(LooksLike::of(b"* ok"), Some(LooksLike::Imap));
    assert_eq!(LooksLike::of(b"HTTP/1.1 400 Bad Request"), Some(LooksLike::Web));
    assert_eq!(LooksLike::of(b"-ERR"), Some(LooksLike::Pop3));
    assert_eq!(LooksLike::of(b"554-no"), Some(LooksLike::Smtp));
    assert_eq!(LooksLike::of(b"\x15\x03\x01\x00\x02"), Some(LooksLike::Tls));
    for nothing in [&b""[..], b"*", b"22", b"\"IMPLEMENTATION\"", b"OK", b"\x16\x02", b"999x"] {
        assert_eq!(LooksLike::of(nothing), None, "{nothing:?}");
    }
}

#[test]
fn checking_a_script_signs_in_sends_it_and_keeps_nothing() {
    let fake = Fake::sieve(world());
    let (account, server) = account(&fake);
    let started = Instant::now();
    assert_eq!(check_with(&account, &server, PASSWORD, OURS, &hurried(), None).unwrap(), Checked::Fine);
    assert!(started.elapsed() < Duration::from_secs(10));
    let world = fake.world();
    assert!(world.heard("AUTHENTICATE") && world.heard("CHECKSCRIPT"));
    assert!(world.scripts.is_empty() && world.active.is_none() && !world.heard("PUTSCRIPT"));
}

#[test]
fn a_check_brings_the_servers_errors_and_warnings_with_their_lines() {
    let refusal = "line 3: error: unknown command 'bogus'.\r\nline 7: error: missing ';'.\r\nyour password correct horse is wrong";
    let fake = Fake::sieve(SieveWorld {
        refuse_scripts_with: Some("bogus".into()),
        refusal: refusal.into(),
        warn_scripts_with: Some(("odd".into(), "line 2: warning: \u{7}odd".into())),
        ..world()
    });
    let (account, server) = account(&fake);
    let Checked::Errors(said) = check(&account, &server, PASSWORD, "bogus;").unwrap() else { panic!("expected errors") };
    assert_eq!(said, "line 3: error: unknown command 'bogus'.\nline 7: error: missing ';'.\nyour password *** is wrong");
    assert_eq!(check(&account, &server, PASSWORD, "# odd\r\nkeep;").unwrap(), Checked::Warnings("line 2: warning: odd".into()));
    // Debug output never shows the server's words.
    assert!(!format!("{:?}", Checked::Errors(said)).contains("bogus"));
    let world = fake.world();
    assert!(world.scripts.is_empty());
}

#[test]
fn a_server_from_before_rfc_5804_isnt_asked_to_check() {
    let fake = Fake::sieve(SieveWorld { version: false, ..world() });
    let (account, server) = account(&fake);
    assert_eq!(check(&account, &server, PASSWORD, OURS).unwrap(), Checked::NotOffered);
    assert!(!fake.world().heard("CHECKSCRIPT"));
}

#[test]
fn a_check_goes_only_to_the_mail_server_and_never_in_the_clear() {
    let fake = Fake::sieve(world());
    let (mut account, mut server) = account(&fake);
    // STARTTLS asked for and not offered: nothing of the owner's is sent.
    server.security = Security::StartTls;
    let err = check_with(&account, &server, PASSWORD, OURS, &hurried(), None).unwrap_err();
    assert!(matches!(err, SieveError::Reach(Reach::NoStartTls { .. })), "{err:?}");
    let heard = fake.world().heard("AUTHENTICATE");
    assert!(!heard);
    // Another host than the account's: no connection at all.
    server.security = Security::None;
    account.incoming = Some(Server { host: "localhost".into(), port: 1, security: Security::None });
    let before = fake.world().connections;
    assert!(matches!(check(&account, &server, PASSWORD, OURS), Err(SieveError::Net(NetError::Config(_)))));
    let after = fake.world().connections;
    assert_eq!(after, before);
    // A wrong password is a refused sign-in, not repeated.
    account.incoming = Some(Server { host: "127.0.0.1".into(), port: 1, security: Security::None });
    let err = check(&account, &server, "wrong horse", OURS).unwrap_err();
    assert!(err.is_refused_sign_in() && !err.to_string().contains("wrong horse"), "{err}");
}

/// The owner's own script, as a webmail wrote it: CRLF and a lone LF, comments, an extension
/// MailCraft doesn't know, a `text:` block, trailing blanks.
const THEIRS: &str = "# rule:[Lists]\r\nrequire [\"fileinto\", \"x-unknown\"];\r\n/* kept\n   as is */\r\nif header :contains \"subject\" \"[list]\" {  \r\n  fileinto \"Lists\";\r\n  x-unknown text:\r\n.. dot\r\n.\r\n;\r\n}\r\n\r\n";

fn theirs_world() -> SieveWorld {
    SieveWorld { scripts: vec![("roundcube".into(), THEIRS.into()), ("spare".into(), "keep;".into())], active: Some("roundcube".into()), ..world() }
}

#[test]
fn the_owners_script_is_read_and_written_back_byte_for_byte_and_stays_active() {
    let fake = Fake::sieve(theirs_world());
    let (account, server) = account(&fake);
    let state = read(&account, &server, PASSWORD, "mailcraft").unwrap();
    let (name, text) = state.active_script.clone().unwrap();
    assert_eq!((name.as_str(), text.as_str()), ("roundcube", THEIRS));
    let edited = text.replace("\"Lists\"", "\"Lists/Old\"");
    let read_digest = digest(&text);
    let change = OwnChange { name: &name, text: &edited, read: &read_digest };
    assert_eq!(write_own(&account, &server, PASSWORD, &change).unwrap(), OwnWritten::Done { warnings: None });
    let world = fake.world();
    assert_eq!(world.script("roundcube").map(str::as_bytes), Some(edited.as_bytes()));
    assert_eq!(world.active.as_deref(), Some("roundcube"));
    // Nothing else: no other script made, switched, renamed or deleted.
    assert_eq!(world.script("spare"), Some("keep;"));
    assert_eq!(world.script("mailcraft"), None);
    assert!(world.heard("HAVESPACE"));
    assert!(!world.heard("SETACTIVE") && !world.heard("DELETESCRIPT") && !world.heard("RENAMESCRIPT"));
    assert_eq!(world.log.iter().filter(|l| l.starts_with("PUTSCRIPT")).count(), 1);
}

#[test]
fn the_owners_script_changed_removed_or_switched_off_since_it_was_read_is_never_written() {
    let fake = Fake::sieve(theirs_world());
    let (account, server) = account(&fake);
    let read_digest = digest(THEIRS);
    let change = OwnChange { name: "roundcube", text: "keep;\r\n", read: &read_digest };
    // Changed in webmail meanwhile.
    let webmail = format!("{THEIRS}discard;\r\n");
    {
        let mut world = fake.world();
        if let Some((_, text)) = world.scripts.iter_mut().find(|(n, _)| n == "roundcube") {
            *text = webmail.clone();
        }
    }
    assert_eq!(write_own(&account, &server, PASSWORD, &change).unwrap(), OwnWritten::Changed { now: Some(webmail.clone()) });
    assert_eq!(fake.world().script("roundcube"), Some(webmail.as_str()));
    // Switched off meanwhile, as it was read.
    {
        let mut world = fake.world();
        if let Some((_, text)) = world.scripts.iter_mut().find(|(n, _)| n == "roundcube") {
            *text = THEIRS.to_string();
        }
        world.active = Some("spare".into());
    }
    assert_eq!(write_own(&account, &server, PASSWORD, &change).unwrap(), OwnWritten::Changed { now: Some(THEIRS.into()) });
    // Removed meanwhile.
    fake.world().scripts.retain(|(n, _)| n != "roundcube");
    assert_eq!(write_own(&account, &server, PASSWORD, &change).unwrap(), OwnWritten::Changed { now: None });
    let world = fake.world();
    assert!(!world.heard("PUTSCRIPT") && !world.heard("SETACTIVE"));
    assert_eq!(world.active.as_deref(), Some("spare"));
}

#[test]
fn the_owners_script_is_not_written_without_room_nor_when_too_large_nor_when_unchanged() {
    let fake = Fake::sieve(SieveWorld { quota: Some(THEIRS.len() + 4), ..theirs_world() });
    let (account, server) = account(&fake);
    let read_digest = digest(THEIRS);
    let longer = format!("{THEIRS}# a comment too many\r\n");
    let change = OwnChange { name: "roundcube", text: &longer, read: &read_digest };
    assert_eq!(write_own(&account, &server, PASSWORD, &change).unwrap(), OwnWritten::NoSpace);
    let huge = "#".repeat(mailcraft_proto::managesieve::MAX_SCRIPT + 1);
    let change = OwnChange { name: "roundcube", text: &huge, read: &read_digest };
    assert_eq!(write_own(&account, &server, PASSWORD, &change).unwrap(), OwnWritten::TooLarge);
    let change = OwnChange { name: "roundcube", text: THEIRS, read: &read_digest };
    assert_eq!(write_own(&account, &server, PASSWORD, &change).unwrap(), OwnWritten::Done { warnings: None });
    let world = fake.world();
    assert!(!world.heard("PUTSCRIPT"));
    assert_eq!(world.script("roundcube"), Some(THEIRS));
    // Only a size is in debug output.
    assert!(!format!("{:?}", OwnWritten::Changed { now: Some(THEIRS.into()) }).contains("Lists"));
}

#[test]
fn the_servers_refusal_of_the_owners_script_leaves_it_as_it_was() {
    let fake =
        Fake::sieve(SieveWorld { refuse_scripts_with: Some("bogus".into()), refusal: "line 2: unknown command 'bogus'".into(), ..theirs_world() });
    let (account, server) = account(&fake);
    let read_digest = digest(THEIRS);
    let change = OwnChange { name: "roundcube", text: "keep;\r\nbogus;\r\n", read: &read_digest };
    let e = write_own(&account, &server, PASSWORD, &change).unwrap_err();
    assert!(e.to_string().contains("unknown command"), "{e}");
    assert_eq!(fake.world().script("roundcube"), Some(THEIRS));
}

/// More scripts on the server than a listing keeps, the owner's active one past the cap: nothing
/// is written, made active or switched off, as the listing can't say which is active or whether
/// MailCraft's script is there (#2058).
#[test]
fn nothing_is_changed_after_a_listing_that_cant_be_kept_whole() {
    let mut scripts: Vec<(String, String)> = (0..256).map(|n| (format!("old {n}"), "keep;".to_string())).collect();
    scripts.push(("roundcube".into(), THEIRS.into()));
    let fake = Fake::sieve(SieveWorld { scripts, active: Some("roundcube".into()), ..world() });
    let (account, server) = account(&fake);
    assert!(write(&account, &server, PASSWORD, &change(OURS, None)).is_err());
    let read_digest = digest(THEIRS);
    assert!(write_own(&account, &server, PASSWORD, &OwnChange { name: "roundcube", text: "keep;\r\n", read: &read_digest }).is_err());
    assert!(deactivate(&account, &server, PASSWORD, "roundcube").is_err());
    let world = fake.world();
    assert!(!world.heard("PUTSCRIPT") && !world.heard("SETACTIVE") && !world.heard("DELETESCRIPT"));
    assert_eq!(world.active.as_deref(), Some("roundcube"));
    assert_eq!(world.script("roundcube"), Some(THEIRS));
}

/// The owner's script already as the save would make it, and still active: a save the server took
/// whose answer was lost, tried again, is done, not a change made elsewhere (#2058).
#[test]
fn a_save_of_the_owners_script_that_reached_the_server_is_known_again() {
    let edited = THEIRS.replace("\"Lists\"", "\"Lists/Old\"");
    let mut world = theirs_world();
    if let Some((_, text)) = world.scripts.iter_mut().find(|(n, _)| n == "roundcube") {
        *text = edited.clone();
    }
    let fake = Fake::sieve(world);
    let (account, server) = account(&fake);
    let read_digest = digest(THEIRS);
    let change = OwnChange { name: "roundcube", text: &edited, read: &read_digest };
    assert_eq!(write_own(&account, &server, PASSWORD, &change).unwrap(), OwnWritten::Done { warnings: None });
    assert!(!fake.world().heard("PUTSCRIPT"));
    // Not when it is no longer the active one.
    fake.world().active = Some("spare".into());
    assert!(matches!(write_own(&account, &server, PASSWORD, &change).unwrap(), OwnWritten::Changed { .. }));
}

/// ManageSieve is made secure with STARTTLS: a server set to be encrypted from the first byte is
/// refused before any connection is made (#2058).
#[test]
fn implicit_tls_is_refused_before_connecting() {
    let fake = Fake::sieve(world());
    let (account, mut server) = account(&fake);
    server.security = Security::Tls;
    let err = read(&account, &server, PASSWORD, "mailcraft").unwrap_err();
    assert!(err.to_string().contains("STARTTLS"), "{err}");
    assert_eq!(fake.world().connections, 0);
}

/// Stopped while a silent server is waited for: no second connection is made to tell why (#2058).
#[test]
fn a_stop_while_waiting_for_a_greeting_makes_no_second_connection() {
    let fake = Fake::sieve(SieveWorld { opening: Opening::Silent, ..world() });
    let (account, server) = account(&fake);
    let stop = std::sync::atomic::AtomicBool::new(false);
    // A wait far longer than the test: the stop, not the wait running out, ends it.
    let patience = Patience { io: Duration::from_secs(30), ..Patience::default() };
    let started = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            // Once the fake has the connection, the client is waiting for its greeting.
            while fake.world().connections == 0 && started.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(5));
            }
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let err = read_with(&account, &server, PASSWORD, "mailcraft", &patience, Some(&stop)).unwrap_err();
        assert!(err.to_string().contains(crate::transport::STOPPED), "{err}");
    });
    assert!(started.elapsed() < Duration::from_secs(10), "{:?}", started.elapsed());
    assert_eq!(fake.world().connections, 1);
}

#[test]
fn a_script_the_server_warns_about_is_written_with_its_warnings() {
    let fake = Fake::sieve(SieveWorld { warn_scripts_with: Some(("odd".into(), "line 2: warning: odd".into())), ..world() });
    let (account, server) = account(&fake);
    let text = "# odd\r\nkeep;\r\n";
    let written = write(&account, &server, PASSWORD, &change(text, None)).unwrap();
    assert!(matches!(&written, Written::Done { active: true, warnings: Some(w) } if w == "line 2: warning: odd"), "{written:?}");
    assert_eq!(fake.world().script("mailcraft"), Some(text));
}

/// A plain connection to the fake, its greeting read up to its `OK`.
fn raw(fake: &FakeSieve) -> (std::io::BufReader<std::net::TcpStream>, std::net::TcpStream) {
    let tcp = std::net::TcpStream::connect(("127.0.0.1", fake.port)).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    (std::io::BufReader::new(tcp.try_clone().unwrap()), tcp)
}

/// The lines up to and with the next `OK`/`NO`/`BYE` line.
fn reply(reader: &mut impl std::io::BufRead) -> Vec<String> {
    let mut lines = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap() == 0 {
            return lines;
        }
        let done = ["OK", "NO", "BYE"].iter().any(|w| line.starts_with(w));
        lines.push(line.trim_end().to_string());
        if done {
            return lines;
        }
    }
}

#[test]
fn the_fake_says_the_same_capabilities_in_its_greeting_and_when_asked() {
    use std::io::Write;
    for version in [true, false] {
        let fake = Fake::sieve(SieveWorld { version, offer_starttls: true, ..world() });
        let (mut reader, mut tcp) = raw(&fake);
        let greeting = reply(&mut reader);
        tcp.write_all(b"CAPABILITY\r\n").unwrap();
        let asked = reply(&mut reader);
        // Both taken (`OK`), so the rows before are the server's capabilities, not a refusal's.
        assert!(greeting.last().unwrap().starts_with("OK") && asked.last().unwrap().starts_with("OK"), "{greeting:?} {asked:?}");
        assert_eq!(greeting.split_last().unwrap().1, asked.split_last().unwrap().1);
        assert_eq!(asked.iter().any(|l| l.starts_with("\"VERSION\"")), version);
        assert!(asked.iter().any(|l| l.starts_with("\"SASL\"")) && asked.iter().any(|l| l == "\"STARTTLS\""));
    }
}

#[test]
fn the_fake_refuses_a_literal_larger_than_any_script_before_making_room_for_it() {
    use std::io::{Read, Write};
    let fake = Fake::sieve(world());
    let (mut reader, mut tcp) = raw(&fake);
    reply(&mut reader);
    tcp.write_all(b"PUTSCRIPT \"a\" {18446744073709551615+}\r\n").unwrap();
    // The connection is closed: nothing was allocated or read for it. Closed, not merely quiet: a
    // read that times out fails the test.
    let mut rest = Vec::new();
    match reader.read_to_end(&mut rest) {
        Ok(_) => {}
        Err(e) if matches!(e.kind(), std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted) => {}
        Err(e) => panic!("the connection wasn't closed: {e}"),
    }
    assert!(rest.is_empty());
    assert!(fake.world().scripts.is_empty());
}

#[test]
fn a_tls_hello_sent_a_byte_at_a_time_still_gets_the_fakes_alert() {
    use std::io::{Read, Write};
    let fake = Fake::sieve(SieveWorld { opening: Opening::ImplicitTls, ..world() });
    let (_, mut tcp) = raw(&fake);
    tcp.write_all(&[0x16]).unwrap();
    tcp.flush().unwrap();
    std::thread::sleep(Duration::from_millis(50));
    tcp.write_all(&[0x03, 0x01, 0x00, 0x00]).unwrap();
    let mut alert = [0u8; 2];
    tcp.read_exact(&mut alert).unwrap();
    assert_eq!(alert, [0x15, 0x03]);
}

#[test]
fn a_tls_alert_that_comes_a_byte_at_a_time_is_still_known_as_tls() {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let peer = std::thread::spawn(move || {
        // Bounded waits: should the probe give up early, the peer doesn't wait for ever.
        let started = Instant::now();
        let mut tcp = loop {
            match listener.accept() {
                Ok((tcp, _)) => break tcp,
                Err(_) if started.elapsed() < Duration::from_secs(10) => std::thread::sleep(Duration::from_millis(5)),
                Err(e) => panic!("no connection came: {e}"),
            }
        };
        tcp.set_nonblocking(false).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut hello = [0u8; 64];
        let _ = tcp.read(&mut hello).unwrap();
        tcp.write_all(&[0x15]).unwrap();
        tcp.flush().unwrap();
        std::thread::sleep(Duration::from_millis(100));
        tcp.write_all(&[0x03, 0x03, 0x00, 0x02, 0x02, 0x28]).unwrap();
        std::thread::sleep(Duration::from_millis(200));
    });
    let server = Server { host: "127.0.0.1".into(), port, security: Security::None };
    let answer =
        crate::transport::answer_to_hello(&server, crate::transport::Service::ManageSieve, Duration::from_secs(5), Duration::from_secs(5), None);
    peer.join().unwrap();
    assert!(crate::transport::is_tls_record(&answer), "{answer:?}");
    assert_eq!(LooksLike::of(&answer), Some(LooksLike::Tls));
}

/// The same without a socket, so the first read surely brings the alert's first byte alone.
#[test]
fn an_answer_whose_first_read_brings_one_byte_of_a_tls_record_is_read_on() {
    let mut pieces = vec![vec![0x15u8], vec![0x03, 0x03, 0x00, 0x02], vec![0x02, 0x28]].into_iter();
    let mut read = |buf: &mut [u8]| -> std::io::Result<usize> {
        let piece = pieces.next().unwrap_or_default();
        buf[..piece.len()].copy_from_slice(&piece);
        Ok(piece.len())
    };
    let answer = crate::transport::first_bytes(&mut read);
    assert_eq!(answer, [0x15, 0x03, 0x03, 0x00, 0x02]);
    // A first byte that can't begin a record isn't read on from.
    let mut pieces = vec![vec![b'*'], vec![b' ', b'O', b'K']].into_iter();
    let mut read = |buf: &mut [u8]| -> std::io::Result<usize> {
        let piece = pieces.next().unwrap_or_default();
        buf[..piece.len()].copy_from_slice(&piece);
        Ok(piece.len())
    };
    assert_eq!(crate::transport::first_bytes(&mut read), b"*");
}

/// Stopped while the TLS hello to a silent server is answered: the stop is seen during that wait,
/// and no reason is made of it.
#[test]
fn a_stop_while_the_tls_hello_is_answered_is_seen_at_once() {
    let fake = Fake::sieve(SieveWorld { opening: Opening::Silent, ..world() });
    let (account, server) = account(&fake);
    let stop = std::sync::atomic::AtomicBool::new(false);
    // The greeting is waited for briefly; the hello's answer (as long again) is cut short.
    let patience = Patience { io: Duration::from_secs(4), ..Patience::default() };
    let started = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            // Once the hello is there, so the stop comes while its answer is waited for.
            hello_reached_the_second_connection(&fake);
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let err = read_with(&account, &server, PASSWORD, "mailcraft", &patience, Some(&stop)).unwrap_err();
        assert!(!matches!(err, SieveError::Reach(_)), "{err:?}");
        assert!(err.to_string().contains(crate::transport::STOPPED), "{err}");
    });
    // The greeting's wait (4 s) and a moment, not the hello's 4 s on top.
    assert!(started.elapsed() < Duration::from_secs(7), "{:?}", started.elapsed());
    assert_eq!(fake.world().connections, 2);
}

/// A banner that comes in pieces is still known by its first words, not by its first piece.
#[test]
fn a_banner_that_comes_in_pieces_is_still_known() {
    let fake = Fake::sieve(SieveWorld { opening: Opening::Trickles(b"* OK [CAPABILITY IMAP4rev1] ready\r\n".to_vec()), ..world() });
    let (account, mut server) = account(&fake);
    server.security = Security::StartTls;
    let patience = Patience { io: Duration::from_secs(5), ..Patience::default() };
    let err = read_with(&account, &server, PASSWORD, "mailcraft", &patience, None).unwrap_err();
    assert!(matches!(&err, SieveError::Reach(Reach::NotManageSieve { looks_like: Some(LooksLike::Imap), .. })), "{err:?}");
}

/// The capabilities are the ones the server says once signed in: they may change then (RFC 5804
/// §1.7).
#[test]
fn the_extensions_are_the_ones_said_after_signing_in() {
    let fake = Fake::sieve(SieveWorld { extensions: "fileinto".into(), extensions_signed_in: Some("fileinto vacation".into()), ..world() });
    let (account, server) = account(&fake);
    let state = read(&account, &server, PASSWORD, "mailcraft").unwrap();
    assert!(state.has_extension("vacation"), "{state:?}");
}

/// Another program makes its own script active while MailCraft's is written: the listing read
/// again before SETACTIVE sees it, and it stays active.
#[test]
fn a_script_made_active_elsewhere_during_a_write_stays_active() {
    let fake = Fake::sieve(SieveWorld {
        scripts: vec![("theirs".into(), "keep;".into())],
        meanwhile: Some(("PUTSCRIPT", Some("theirs".into()))),
        ..world()
    });
    let (account, server) = account(&fake);
    let written = write(&account, &server, PASSWORD, &change(OURS, None)).unwrap();
    assert!(matches!(&written, Written::AnotherActive { active, .. } if active == "theirs"), "{written:?}");
    let world = fake.world();
    assert!(!world.heard("SETACTIVE"));
    assert_eq!((world.active.as_deref(), world.script("mailcraft")), (Some("theirs"), Some(OURS)));
}

/// The owner's script made inactive elsewhere while its text was read: the listing, read after the
/// text, sees it, and nothing is written.
#[test]
fn the_owners_script_switched_off_while_it_was_read_is_not_written() {
    let fake = Fake::sieve(SieveWorld { meanwhile: Some(("GETSCRIPT", Some("spare".into()))), ..theirs_world() });
    let (account, server) = account(&fake);
    let read_digest = digest(THEIRS);
    let change = OwnChange { name: "roundcube", text: "keep;\r\n", read: &read_digest };
    assert!(matches!(write_own(&account, &server, PASSWORD, &change).unwrap(), OwnWritten::Changed { .. }));
    let world = fake.world();
    assert!(!world.heard("PUTSCRIPT"));
    assert_eq!(world.script("roundcube"), Some(THEIRS));
}

/// The fake refuses to delete a script it doesn't have, as RFC 5804 §2.10 says.
#[test]
fn the_fake_refuses_to_delete_a_script_it_doesnt_have() {
    let fake = Fake::sieve(SieveWorld { scripts: vec![("old".into(), "keep;".into())], ..world() });
    let (mut reader, mut tcp) = raw(&fake);
    reply(&mut reader);
    let sign_in = mailcraft_charset::base64::STANDARD.encode(format!("\0ada\0{PASSWORD}"));
    std::io::Write::write_all(&mut tcp, format!("AUTHENTICATE \"PLAIN\" \"{sign_in}\"\r\n").as_bytes()).unwrap();
    assert!(reply(&mut reader).last().unwrap().starts_with("OK"));
    std::io::Write::write_all(&mut tcp, b"DELETESCRIPT \"gone\"\r\n").unwrap();
    assert!(reply(&mut reader).last().unwrap().starts_with("NO (NONEXISTENT)"));
    std::io::Write::write_all(&mut tcp, b"DELETESCRIPT \"old\"\r\n").unwrap();
    assert_eq!(reply(&mut reader).last().map(String::as_str), Some("OK"));
    assert!(fake.world().scripts.is_empty());
}

/// A greeting that came only in part when Send/Receive is stopped: the stop is said, not taken for
/// something else answering.
#[test]
fn a_stop_while_a_greeting_comes_in_pieces_is_said_as_a_stop() {
    let fake = Fake::sieve(SieveWorld { opening: Opening::Says(b"* ".to_vec()), ..world() });
    let (account, server) = account(&fake);
    let stop = std::sync::atomic::AtomicBool::new(false);
    let patience = Patience { io: Duration::from_secs(4), ..Patience::default() };
    let started = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while fake.world().connections < 1 && started.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(5));
            }
            // While the rest of the greeting is waited for.
            std::thread::sleep(Duration::from_millis(300));
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let err = read_with(&account, &server, PASSWORD, "mailcraft", &patience, Some(&stop)).unwrap_err();
        assert!(!matches!(err, SieveError::Reach(_)), "{err:?}");
        assert!(err.to_string().contains(crate::transport::STOPPED), "{err}");
    });
    assert!(started.elapsed() < Duration::from_secs(4), "{:?}", started.elapsed());
    assert_eq!(fake.world().connections, 1);
}

/// A probe already stopped makes no connection at all.
#[test]
fn a_probe_already_stopped_connects_nowhere() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    listener.set_nonblocking(true).unwrap();
    let server = Server { host: "127.0.0.1".into(), port, security: Security::None };
    let stop = std::sync::atomic::AtomicBool::new(true);
    let answer = crate::transport::answer_to_hello(
        &server,
        crate::transport::Service::ManageSieve,
        Duration::from_secs(5),
        Duration::from_secs(5),
        Some(&stop),
    );
    assert!(answer.is_empty());
    std::thread::sleep(Duration::from_millis(100));
    assert!(matches!(listener.accept(), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock));
}

/// MailCraft's script active, and another program makes its own active while it is written: the
/// listing read after the write sees it, and it stays active.
#[test]
fn a_script_made_active_elsewhere_while_ours_was_active_stays_active() {
    let old = "keep;\r\n";
    let fake = Fake::sieve(SieveWorld {
        scripts: vec![("mailcraft".into(), old.into()), ("theirs".into(), "keep;".into())],
        active: Some("mailcraft".into()),
        meanwhile: Some(("PUTSCRIPT", Some("theirs".into()))),
        ..world()
    });
    let (account, server) = account(&fake);
    let last = digest(old);
    let written = write(&account, &server, PASSWORD, &change(OURS, Some(&last))).unwrap();
    assert!(matches!(&written, Written::AnotherActive { active, .. } if active == "theirs"), "{written:?}");
    let world = fake.world();
    assert!(!world.heard("SETACTIVE"));
    assert_eq!((world.active.as_deref(), world.script("mailcraft")), (Some("theirs"), Some(OURS)));
}

/// The server's extension words, which it could fill with anything, stay out of debug output.
#[test]
fn the_servers_extensions_stay_out_of_the_states_debug_output() {
    let state = SieveState { extensions: vec!["fileinto".into(), "hunter2".into()], ..SieveState::default() };
    let shown = format!("{state:?}");
    assert!(!shown.contains("hunter2") && !shown.contains("fileinto"), "{shown}");
    assert!(shown.contains("extensions: 2"), "{shown}");
    assert!(state.has_extension("FILEINTO"));
}

/// A server that ends the session with a referral when its capabilities are asked for again, or
/// when asked whether there is room: the referral is said, not taken for a plain refusal and
/// followed by a command on a session that is over.
#[test]
fn a_referral_that_ends_the_session_after_signing_in_is_said_as_one() {
    let fake = Fake::sieve(SieveWorld { refer_at: Some("CAPABILITY"), ..world() });
    let (acc, server) = account(&fake);
    let err = read(&acc, &server, PASSWORD, "mailcraft").unwrap_err();
    assert!(err.to_string().contains("another server"), "{err}");
    assert!(!fake.world().heard("LISTSCRIPTS"));

    let fake = Fake::sieve(SieveWorld { refer_at: Some("HAVESPACE"), ..theirs_world() });
    let (account, server) = account(&fake);
    let read_digest = digest(THEIRS);
    let change = OwnChange { name: "roundcube", text: "keep;\r\n", read: &read_digest };
    let err = write_own(&account, &server, PASSWORD, &change).unwrap_err();
    assert!(err.to_string().contains("another server"), "{err}");
    assert!(!fake.world().heard("GETSCRIPT"));
}

/// MailCraft's script active, written without being made active, while another program makes its
/// own active: what is said of it is the listing after the write, not the one before.
#[test]
fn a_script_written_without_activating_is_said_active_as_it_is_after_the_write() {
    let old = "keep;\r\n";
    let fake = Fake::sieve(SieveWorld {
        scripts: vec![("mailcraft".into(), old.into()), ("theirs".into(), "keep;".into())],
        active: Some("mailcraft".into()),
        meanwhile: Some(("PUTSCRIPT", Some("theirs".into()))),
        ..world()
    });
    let (account, server) = account(&fake);
    let last = digest(old);
    let written = write(&account, &server, PASSWORD, &ScriptChange { activate: false, ..change(OURS, Some(&last)) }).unwrap();
    assert_eq!(written, Written::Done { active: false, warnings: None });
    let world = fake.world();
    assert!(!world.heard("SETACTIVE"));
    assert_eq!((world.active.as_deref(), world.script("mailcraft")), (Some("theirs"), Some(OURS)));
}

/// The owner's script removed elsewhere, on a server that refuses GETSCRIPT without saying
/// NONEXISTENT: the listing confirms it is gone, and that is said as a change, not an error.
#[test]
fn the_owners_script_removed_on_a_server_that_doesnt_say_nonexistent_is_a_change() {
    let fake = Fake::sieve(SieveWorld { scripts: vec![("spare".into(), "keep;".into())], active: None, bare_nonexistent: true, ..world() });
    let (account, server) = account(&fake);
    let read_digest = digest(THEIRS);
    let change = OwnChange { name: "roundcube", text: "keep;\r\n", read: &read_digest };
    assert_eq!(write_own(&account, &server, PASSWORD, &change).unwrap(), OwnWritten::Changed { now: None });
    assert!(!fake.world().heard("PUTSCRIPT"));
}

/// The server's words about a script stay within the size an editor is given once the secret is
/// blanked out of them, though a short secret takes more room blanked out than it did.
#[test]
fn a_checks_words_stay_within_their_size_once_the_secret_is_blanked_out() {
    // Each "a^Ab" becomes "ab" once the control character is gone, and then "***".
    let refusal = format!("line 1:\n{}", "a\u{1}b ".repeat(1_100));
    let fake = Fake::sieve(SieveWorld { password: "ab".into(), refuse_scripts_with: Some("bad".into()), refusal, ..world() });
    let (account, server) = account(&fake);
    let Checked::Errors(text) = check(&account, &server, "ab", "bad;").unwrap() else { panic!("not refused") };
    assert!(text.len() <= mailcraft_proto::managesieve::MAX_CHECK_TEXT, "{} bytes", text.len());
    assert!(!text.contains("ab") && text.contains("***"), "{text}");
}

/// A STARTTLS handshake that stalls is given up as soon as Send/Receive is stopped, and said as a
/// stop, not as a failed secure connection; nothing of the owner's was sent.
#[test]
fn a_stop_while_the_starttls_handshake_stalls_is_seen_at_once() {
    let fake = Fake::sieve(SieveWorld { offer_starttls: true, stall_tls: true, ..world() });
    let (account, mut server) = account(&fake);
    server.security = Security::StartTls;
    let stop = std::sync::atomic::AtomicBool::new(false);
    let started = Instant::now();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while !fake.world().heard("STARTTLS") && started.elapsed() < Duration::from_secs(20) {
                std::thread::sleep(Duration::from_millis(5));
            }
            // While the handshake is waited for.
            std::thread::sleep(Duration::from_millis(300));
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        let err = read_with(&account, &server, PASSWORD, "mailcraft", &Patience::default(), Some(&stop)).unwrap_err();
        assert!(!matches!(err, SieveError::Reach(_)), "{err:?}");
        assert!(err.to_string().contains(crate::transport::STOPPED), "{err}");
    });
    // Not the handshake's 30 seconds.
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
    assert!(!fake.world().heard("AUTHENTICATE"));
}

/// The extensions of a TLS hello (type, then its data), or `None` when it isn't one.
fn hello_extensions(record: &[u8]) -> Option<Vec<u16>> {
    let u16_at = |at: usize| Some(u16::from_be_bytes([*record.get(at)?, *record.get(at + 1)?]));
    // Record header (5), handshake header (4), version (2), random (32).
    let mut at = 43;
    at += 1 + usize::from(*record.get(at)?);
    at += 2 + usize::from(u16_at(at)?);
    at += 1 + usize::from(*record.get(at)?);
    let end = at + 2 + usize::from(u16_at(at)?);
    at += 2;
    let mut out = Vec::new();
    while at + 4 <= end {
        out.push(u16_at(at)?);
        at += 4 + usize::from(u16_at(at + 2)?);
    }
    Some(out)
}

/// The probe that tells why a server is silent resumes no session an earlier connection to that
/// name left (its ticket would tell the server whose it is), though the shared settings would.
#[test]
fn the_probes_hello_resumes_no_earlier_session() {
    crate::tls_test_support::with_tls(|server_config| {
        let shared = crate::tls::client_config(crate::tls::Purpose::Mail).unwrap();
        // A connection with the shared settings, which leaves a ticket for "localhost".
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let serving = std::thread::spawn(move || {
            let (tcp, _) = listener.accept().unwrap();
            let conn = rustls::ServerConnection::new(server_config).unwrap();
            let mut tls = rustls::StreamOwned::new(conn, tcp);
            std::io::Write::write_all(&mut tls, b"hi").unwrap();
            std::io::Write::flush(&mut tls).unwrap();
            let mut rest = Vec::new();
            let _ = std::io::Read::read_to_end(&mut tls, &mut rest);
        });
        let tcp = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let name = rustls::pki_types::ServerName::try_from("localhost").unwrap();
        let conn = rustls::ClientConnection::new(shared.clone(), name.clone()).unwrap();
        let mut tls = rustls::StreamOwned::new(conn, tcp);
        let mut hi = [0u8; 2];
        std::io::Read::read_exact(&mut tls, &mut hi).unwrap();
        tls.conn.send_close_notify();
        let _ = std::io::Write::flush(&mut tls);
        drop(tls);
        serving.join().unwrap();

        // pre_shared_key (41): a TLS 1.3 session resumed.
        const PSK: u16 = 41;
        let probe = crate::transport::probe_hello(&shared, "localhost".into()).unwrap();
        let extensions = hello_extensions(&probe).unwrap();
        assert!(!extensions.is_empty() && !extensions.contains(&PSK), "{extensions:?}");
        // The shared settings, after the probe, still had a session to resume.
        let mut again = rustls::ClientConnection::new(shared.clone(), name).unwrap();
        let mut resumed = Vec::new();
        again.write_tls(&mut resumed).unwrap();
        assert!(hello_extensions(&resumed).unwrap().contains(&PSK), "the shared settings resume nothing: the test proves nothing");
    });
}
