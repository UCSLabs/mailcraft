// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! One certificate the owner trusts for an IMAP or SMTP server (#1413), against the fake IMAP
//! server on this machine. The certificate is made the way a mail bridge on the owner's own
//! computer makes its own (Proton Mail Bridge, observed): self-signed, for `127.0.0.1`, and
//! marked as a certificate authority, which the system's check refuses outright
//! (`CaUsedAsEndEntity` on Linux and FreeBSD) whoever trusts it. Nothing here reaches the network.
use std::sync::Arc;

use mailcraft_model::{Account, Security, Server};
use rcgen::{BasicConstraints, CertificateParams, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair, KeyUsagePurpose, SanType};
use rustls::ServerConfig;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};

use crate::NetError;
use crate::cert::{self, CertificateFault, CertificateProblem};
use crate::fake::{Fake, ImapWorld, MailIo};

const USER: &str = "user@example.org";
const PASSWORD: &str = "invented";

/// The server settings for a bridge's own certificate, valid from `from` to `to` (years), and
/// its DER.
fn bridge_certificate(from: i32, to: i32) -> (Arc<ServerConfig>, Vec<u8>) {
    let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
    params.subject_alt_names = vec![SanType::IpAddress(std::net::IpAddr::from([127, 0, 0, 1]))];
    params.distinguished_name.push(DnType::CountryName, "CH");
    params.distinguished_name.push(DnType::OrganizationName, "Example Bridge");
    params.distinguished_name.push(DnType::CommonName, "127.0.0.1");
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature, KeyUsagePurpose::KeyEncipherment, KeyUsagePurpose::KeyCertSign];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth, ExtendedKeyUsagePurpose::ClientAuth];
    params.not_before = rcgen::date_time_ymd(from, 1, 1);
    params.not_after = rcgen::date_time_ymd(to, 1, 1);
    let key = KeyPair::generate().unwrap();
    let certificate = params.self_signed(&key).unwrap();
    let der = certificate.der().to_vec();
    let config = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![CertificateDer::from(der.clone())], PrivatePkcs8KeyDer::from(key.serialize_der()).into())
        .unwrap();
    (Arc::new(config), der)
}

fn year() -> i32 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    1970 + i32::try_from(now / 31_556_952).unwrap()
}

/// A fake IMAP server on this machine that offers STARTTLS and then shakes hands with `server`.
fn imap(server: Arc<ServerConfig>) -> Fake<ImapWorld> {
    Fake::imap(ImapWorld {
        user: USER.into(),
        password: PASSWORD.into(),
        offer_starttls: true,
        starttls_upgrade: Some(Arc::new(move |stream| -> Box<dyn MailIo> {
            let connection = rustls::ServerConnection::new(server.clone()).unwrap();
            Box::new(rustls::StreamOwned::new(connection, stream))
        })),
        ..Default::default()
    })
}

fn account(port: u16, trusted: &str) -> Account {
    Account {
        email: USER.into(),
        incoming: Some(Server { host: "127.0.0.1".into(), port, security: Security::StartTls, trusted: trusted.into() }),
        ..Default::default()
    }
}

/// What the check said of the certificate, which it must have stopped at; no password went.
fn stopped_at(peer: &Fake<ImapWorld>, trusted: &str) -> CertificateProblem {
    let Err(error) = crate::sync::open_imap(&account(peer.port, trusted), PASSWORD) else { panic!("the connection was allowed") };
    let NetError::Certificate(problem) = error else { panic!("refused, but not at the certificate: {error}") };
    assert!(!signed_in(peer), "a password went to a server whose certificate wasn't accepted");
    *problem
}

fn signed_in(peer: &Fake<ImapWorld>) -> bool {
    peer.world().log.iter().any(|line| line.contains(" LOGIN ") || line.contains("AUTHENTICATE"))
}

#[test]
fn a_bridges_own_certificate_is_shown_for_trust_before_the_password_goes() {
    let (server, der) = bridge_certificate(year() - 1, year() + 10);
    let peer = imap(server);
    let CertificateProblem::NotTrusted(info) = stopped_at(&peer, "") else { panic!("not offered for trust") };
    // Setup shows what it needs to: the fingerprint of exactly this certificate, and its names.
    assert_eq!(info.fingerprint, cert::fingerprint(&der));
    assert!(info.subject.contains("127.0.0.1"), "{}", info.subject);
    assert!(info.issuer.contains("Example Bridge"), "{}", info.issuer);
    // And what `test_account` says of it, which setup is given, is the same question.
    let checked = crate::check_account(&account(peer.port, ""), PASSWORD);
    assert!(matches!(checked, Err((Some(crate::MailServer::Incoming), NetError::Certificate(_)))), "{checked:?}");
}

#[test]
fn the_systems_check_alone_refuses_a_bridges_certificate_as_an_authority() {
    // Why a fingerprint is needed at all: the system's verifier, trusted or not, won't take a
    // certificate authority's certificate as a server's. This is what the owner met before #1413.
    let (server, _) = bridge_certificate(year() - 1, year() + 10);
    let peer = imap(server);
    let server = Server { host: "127.0.0.1".into(), port: peer.port, security: Security::StartTls, ..Default::default() };
    let (stream, host) = crate::transport::open(&server, crate::transport::Service::Imap, &Default::default()).unwrap();
    let plain = mailcraft_proto::imap::Imap::connect(stream).unwrap().starttls().unwrap();
    let Err(NetError::Tls { reason, .. }) = crate::transport::upgrade(plain, &host, None) else { panic!("the system's check took it") };
    #[cfg(all(unix, not(target_vendor = "apple")))]
    assert!(reason.to_string().contains("CaUsedAsEndEntity"), "{reason}");
    assert!(!signed_in(&peer));
}

#[test]
fn the_certificate_the_owner_trusted_connects_and_signs_in() {
    let (server, der) = bridge_certificate(year() - 1, year() + 10);
    let peer = imap(server);
    let trusted = cert::fingerprint(&der);
    let opened = crate::sync::open_imap(&account(peer.port, &trusted), PASSWORD);
    assert!(opened.is_ok(), "{:?}", opened.err().map(|e| e.to_string()));
    assert!(signed_in(&peer));
    // Upper case is the same fingerprint.
    assert_eq!(crate::test_account(&account(peer.port, &trusted.to_ascii_uppercase()), PASSWORD), Ok(()));
}

#[test]
fn another_certificate_than_the_trusted_one_asks_again_and_sends_nothing() {
    let (server, _) = bridge_certificate(year() - 1, year() + 10);
    let (_, other) = bridge_certificate(year() - 1, year() + 10);
    let peer = imap(server);
    let problem = stopped_at(&peer, &cert::fingerprint(&other));
    assert!(matches!(problem, CertificateProblem::Changed(_)), "{problem:?}");
    assert!(problem.can_be_trusted());
}

#[test]
fn an_expired_certificate_is_never_offered_and_no_fingerprint_lets_it_in() {
    let (server, der) = bridge_certificate(year() - 5, year() - 1);
    let peer = imap(server);
    for trusted in [String::new(), cert::fingerprint(&der)] {
        let problem = stopped_at(&peer, &trusted);
        assert!(matches!(problem, CertificateProblem::Unacceptable(CertificateFault::Expired, _)), "{problem:?}");
        assert!(!problem.can_be_trusted());
    }
}

#[test]
fn a_fingerprint_that_is_no_fingerprint_is_refused_before_connecting() {
    let (server, _) = bridge_certificate(year() - 1, year() + 10);
    let peer = imap(server);
    let Err(error) = crate::sync::open_imap(&account(peer.port, "not-a-fingerprint"), PASSWORD) else { panic!("connected") };
    assert!(matches!(error, NetError::Config(_)), "{error}");
    assert!(peer.world().log.is_empty(), "{:?}", peer.world().log);
}

#[test]
fn an_account_that_signs_in_on_its_providers_page_never_connects_by_a_fingerprint() {
    // Its token goes only to a server the system trusts: a fingerprint is refused before any
    // connection, even one of exactly the certificate shown, by every way mail goes out or comes
    // in (incoming over IMAP, outgoing over SMTP).
    let (server, der) = bridge_certificate(year() - 1, year() + 10);
    let fingerprint = cert::fingerprint(&der);
    let oauth = Some(mailcraft_model::OAuth { provider: mailcraft_model::OAuthProvider::Microsoft, ..Default::default() });
    let pinned = |port| Some(Server { host: "127.0.0.1".into(), port, security: Security::StartTls, trusted: fingerprint.clone() });

    let imap_peer = imap(server);
    let incoming = Account { oauth: oauth.clone(), incoming: pinned(imap_peer.port), ..account(0, "") };
    let smtp_peer =
        Fake::smtp(crate::fake::SmtpWorld { user: USER.into(), token: "an-invented-token".into(), offer_starttls: true, ..Default::default() });
    let outgoing = Account { oauth, incoming: None, outgoing: pinned(smtp_peer.port), ..account(0, "") };

    let cases: [(&str, Option<NetError>, usize); 2] = [
        ("incoming", crate::sync::open_imap(&incoming, "an-invented-token").err(), imap_peer.world().log.len()),
        ("outgoing", crate::send::open_smtp(&outgoing, "an-invented-token").err(), smtp_peer.world().log.len()),
    ];
    for (which, error, lines) in cases {
        assert!(matches!(error, Some(NetError::Config(_))), "{which}: {error:?}");
        assert_eq!(lines, 0, "{which}: something was said to the server");
    }
    assert_eq!(smtp_peer.world().connections, 0);
}

#[test]
fn a_pin_for_a_major_providers_own_server_never_connects() {
    // `mail_tls` is asked directly, and it answers before any socket is opened: a pin for Google's
    // or Microsoft's own server is refused outright, app-password account or not (#1413). Nothing
    // here can reach those real hosts, whatever a regression does.
    for host in ["imap.gmail.com", "outlook.office365.com", "[imap.gmail.com]", "[outlook.office365.com]"] {
        let server = Server { host: host.into(), port: 993, security: Security::Tls, trusted: "ab".repeat(32) };
        let account = Account { email: USER.into(), incoming: Some(server.clone()), ..Default::default() };
        let refused = crate::transport::mail_tls(&account, &server).err();
        assert!(matches!(refused, Some(NetError::Config(_))), "{host}: {refused:?}");
        // The same server with no pin is let through to the usual check: the guard is the pin's alone.
        let unpinned = Server { trusted: String::new(), ..server };
        assert!(crate::transport::mail_tls(&account, &unpinned).is_ok(), "{host} unpinned");
    }
}

// --- #1413 blocking 3: every connection site, both securities ------------------------------------

/// A TLS server that takes over a connection, from `cfg`: for implicit TLS (from the first byte)
/// and after STARTTLS alike.
fn tls_server(cfg: Arc<ServerConfig>) -> Arc<dyn Fn(Box<dyn MailIo>) -> Box<dyn MailIo> + Send + Sync> {
    Arc::new(move |stream| Box::new(rustls::StreamOwned::new(rustls::ServerConnection::new(cfg.clone()).unwrap(), stream)))
}

/// A fake IMAP server that presents `cfg`, over STARTTLS or from the first byte (`implicit`).
fn imap_tls(cfg: Arc<ServerConfig>, implicit: bool) -> Fake<ImapWorld> {
    let wrap = tls_server(cfg);
    Fake::imap(ImapWorld {
        user: USER.into(),
        password: PASSWORD.into(),
        offer_starttls: !implicit,
        starttls_upgrade: (!implicit).then(|| wrap.clone()),
        implicit_tls: implicit.then_some(wrap),
        ..Default::default()
    })
}

/// A fake SMTP server that presents `cfg`, over STARTTLS or from the first byte (`implicit`).
fn smtp_tls(cfg: Arc<ServerConfig>, implicit: bool) -> Fake<crate::fake::SmtpWorld> {
    let wrap = tls_server(cfg);
    Fake::smtp(crate::fake::SmtpWorld {
        user: USER.into(),
        password: PASSWORD.into(),
        auth: true,
        offer_starttls: !implicit,
        starttls_upgrade: (!implicit).then(|| wrap.clone()),
        tls: implicit.then_some(wrap),
        ..Default::default()
    })
}

fn account_for(service: &str, port: u16, security: Security, trusted: &str) -> Account {
    let server = Some(Server { host: "127.0.0.1".into(), port, security, trusted: trusted.into() });
    match service {
        "imap" => Account { email: USER.into(), incoming: server, ..Default::default() },
        _ => Account { email: USER.into(), outgoing: server, ..Default::default() },
    }
}

#[test]
fn the_certificate_is_checked_at_every_connection_site_and_both_securities() {
    // The maintainer's blocking 3: IMAP and SMTP, implicit TLS and STARTTLS. An untrusted
    // certificate stops before any LOGIN/AUTH; the same certificate, pinned, connects and signs in.
    for implicit in [true, false] {
        let security = if implicit { Security::Tls } else { Security::StartTls };
        for service in ["imap", "smtp"] {
            let (cfg, der) = bridge_certificate(year() - 1, year() + 10);
            // Untrusted: the check stops the connection, and nothing is signed in.
            let (port, log) = spin_up(service, cfg.clone(), implicit);
            let error = connect(service, &account_for(service, port, security, ""));
            assert!(matches!(error.as_ref(), Some(NetError::Certificate(_))), "{service} implicit={implicit}: {error:?}");
            assert!(!authenticated(&log()), "{service} implicit={implicit}: a sign-in went to an untrusted server");

            // Pinned by its fingerprint: the connection is made and the sign-in goes through.
            let (port2, log2) = spin_up(service, cfg, implicit);
            let ok = connect(service, &account_for(service, port2, security, &cert::fingerprint(&der)));
            assert!(ok.is_none(), "{service} implicit={implicit}: {ok:?}");
            assert!(authenticated(&log2()), "{service} implicit={implicit}: the pinned connection didn't sign in");
        }
    }
}

/// Start the right fake, and return its port and a reader of its line log.
fn spin_up(service: &str, cfg: Arc<ServerConfig>, implicit: bool) -> (u16, Box<dyn Fn() -> Vec<String>>) {
    if service == "imap" {
        let peer = imap_tls(cfg, implicit);
        (peer.port, Box::new(move || peer.world().log.clone()))
    } else {
        let peer = smtp_tls(cfg, implicit);
        (peer.port, Box::new(move || peer.world().log.clone()))
    }
}

/// Open the account's one server and return the error, if any; `None` on success.
fn connect(service: &str, account: &Account) -> Option<NetError> {
    if service == "imap" { crate::sync::open_imap(account, PASSWORD).err() } else { crate::send::open_smtp(account, PASSWORD).err() }
}

/// Whether the server's log shows a sign-in was attempted.
fn authenticated(log: &[String]) -> bool {
    log.iter().any(|l| l.contains(" LOGIN ") || l.contains("AUTHENTICATE") || l.starts_with("AUTH "))
}
