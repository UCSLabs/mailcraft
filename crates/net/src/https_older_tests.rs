// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #1881 on Windows: the owner's yes to older encryption goes with that account's requests and
//! connections alone, and over the system's TLS a certificate gets the very check, and so the very
//! question for the owner, that it gets over rustls.

use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;

use super::*;

/// Notes, for each handshake, whether the client offered a CBC suite: the system's TLS
/// (Schannel) does, rustls never does. That is how a test sees which of the two spoke. Beside
/// it, whether the client offered a TLS 1.3 suite too.
#[derive(Debug)]
struct OffersCbc {
    inner: Arc<dyn ResolvesServerCert>,
    seen: Arc<Mutex<Vec<(bool, bool)>>>,
}

impl ResolvesServerCert for OffersCbc {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let offers = |kind: &str| hello.cipher_suites().iter().any(|suite| format!("{suite:?}").contains(kind));
        self.seen.lock().unwrap().push((offers("_CBC_"), offers("TLS13_")));
        self.inner.resolve(hello)
    }
}

/// `config`, noting into `seen` what each client offered.
fn noting(config: Arc<ServerConfig>, seen: &Arc<Mutex<Vec<(bool, bool)>>>) -> Arc<ServerConfig> {
    let mut config = (*config).clone();
    config.cert_resolver = Arc::new(OffersCbc { inner: config.cert_resolver.clone(), seen: seen.clone() });
    Arc::new(config)
}

/// `server` has refused the usual way, as one that offers only older encryption does: the account
/// that agreed goes to the system's TLS at once. (These servers speak both.)
fn refusing(server: &Server) {
    let port = server.url().split(':').nth(2).and_then(|rest| rest.split('/').next()).and_then(|port| port.parse().ok()).unwrap();
    for ip in [std::net::IpAddr::from([127, 0, 0, 1]), std::net::Ipv6Addr::LOCALHOST.into()] {
        crate::transport::refused_the_usual_way((ip, port).into());
    }
}

/// A yes isn't for good: while the server isn't known to refuse it, the usual way is tried first.
#[test]
fn an_account_that_agreed_gets_the_usual_way_back_when_its_server_offers_it() {
    let (config, der) = self_signed(&["localhost"], year() - 1, year() + 1);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let server = Server::start(noting(config, &seen));
    assert_eq!(get_as(&server.url(), &cert::fingerprint(&der), OlderEncryption::Agreed).unwrap().status, 200);
    assert_eq!(*seen.lock().unwrap(), [(false, true)]);
}

fn get_as(url: &str, trusted: &str, older_encryption: OlderEncryption) -> Result<Response, NetError> {
    let fields = [("Authorization", "Basic c2VjcmV0OnNlY3JldA=="), ("Accept", "text/xml")];
    send(&Request { method: "POST", url, fields: &fields, body: b"<a/>", max_response: 4096, trusted, older_encryption })
}

#[test]
fn the_owner_s_yes_goes_with_that_account_s_requests_alone() {
    let (config, der) = self_signed(&["localhost"], year() - 1, year() + 1);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let server = Server::start(noting(config, &seen));
    refusing(&server);
    let trusted = cert::fingerprint(&der);
    let last = || seen.lock().unwrap().last().map(|(cbc, _)| *cbc);
    // One account agreed, another (the same server) did not, and a third isn't asked at all: each
    // goes its own way, whatever the order, and nothing one said is left for the next.
    for (older, by_the_system) in [
        (OlderEncryption::Agreed, true),
        (OlderEncryption::Ask, false),
        (OlderEncryption::Agreed, true),
        (OlderEncryption::Never, false),
        (OlderEncryption::Agreed, true),
    ] {
        assert_eq!(get_as(&server.url(), &trusted, older).unwrap().status, 200, "{older:?}");
        assert_eq!(last(), Some(by_the_system), "{older:?}");
    }
    // A held connection too (one at a time: the server serves them in turn).
    let mut agreed = Connection::open(&server.url(), &trusted, OlderEncryption::Agreed).unwrap();
    assert_eq!(last(), Some(true));
    assert!(agreed.end_point_hash().is_some(), "the certificate of a system connection is there for channel binding");
    let fields = [("Accept", "text/xml")];
    let request = Request {
        method: "POST",
        url: &server.url(),
        fields: &fields,
        body: b"<a/>",
        max_response: 4096,
        trusted: "",
        older_encryption: OlderEncryption::Never,
    };
    assert_eq!(agreed.send(&request).unwrap().body, b"hello");
    let mut asked = Connection::open(&server.url(), &trusted, OlderEncryption::Ask).unwrap();
    assert_eq!(last(), Some(false));
    assert_eq!(asked.send(&request).unwrap().body, b"hello");
    // A large answer that may be called off while it comes, over the system's TLS too.
    let large = Request { trusted: &trusted, older_encryption: OlderEncryption::Agreed, ..request };
    assert_eq!(send_heard(&large, MOST_PATIENCE, &|| true, &|| false, &mut |_, _| {}).unwrap().body, b"hello");
    assert_eq!(last(), Some(true));
    assert!(is_stopped(&send_heard(&large, MOST_PATIENCE, &|| true, &|| true, &mut |_, _| {}).unwrap_err()));
    // The system's TLS is held to TLS 1.2, whatever the system would allow: no TLS 1.3 beside its
    // CBC suites (and, by the same setting, nothing older than 1.2).
    assert!(seen.lock().unwrap().iter().all(|(cbc, tls13)| !(*cbc && *tls13)), "{:?}", seen.lock().unwrap());
}

#[test]
fn over_the_system_s_tls_a_certificate_gets_the_same_check_and_the_same_question() {
    let agreed = |url: &str, trusted: &str| get_as(url, trusted, OlderEncryption::Agreed);
    // Not trusted, and not chosen: refused with what setup shows the owner, and nothing sent.
    let (config, der) = self_signed(&["localhost"], year() - 1, year() + 1);
    let server = Server::start(config);
    refusing(&server);
    let CertificateProblem::NotTrusted(info) = problem(agreed(&server.url(), "")) else { panic!("not offered for trust") };
    assert_eq!(info.fingerprint, cert::fingerprint(&der));
    assert_eq!(server.asked(), 0);
    // The one the owner chose: accepted, and the request goes.
    let answer = agreed(&server.url(), &cert::fingerprint(&der)).unwrap();
    assert_eq!((answer.status, answer.body.as_slice()), (200, &b"hello"[..]));
    // Another than the chosen one asks again, before anything is sent.
    let (other, _) = self_signed(&["localhost"], year() - 1, year() + 1);
    let elsewhere = Server::start(other);
    refusing(&elsewhere);
    assert!(matches!(problem(agreed(&elsewhere.url(), &cert::fingerprint(&der))), CertificateProblem::Changed(_)));
    assert_eq!(elsewhere.asked(), 0);
    // Out of date or for another name: never accepted, its fingerprint or not.
    let (expired, expired_der) = self_signed(&["localhost"], year() - 4, year() - 2);
    let (wrong, wrong_der) = self_signed(&["mail.example.org"], year() - 1, year() + 1);
    for (config, der, fault) in [(expired, expired_der, CertificateFault::Expired), (wrong, wrong_der, CertificateFault::WrongName)] {
        let server = Server::start(config);
        refusing(&server);
        let found = problem(agreed(&server.url(), &cert::fingerprint(&der)));
        assert!(matches!(&found, CertificateProblem::Unacceptable(have, _) if *have == fault), "{fault:?}: {found:?}");
        assert_eq!(server.asked(), 0);
    }
    // And one the system trusts needs nothing more.
    let authority = Authority::new("MailCraft Test Authority");
    let trusted = Server::start(authority.server(&["localhost"]));
    refusing(&trusted);
    trusting(vec![authority.root()], || assert_eq!(agreed(&trusted.url(), "").unwrap().status, 200));
}

/// The second condition of #2990 on the wire: with one Exchange account agreed to, every other way
/// to the very same server goes through rustls, without a CBC suite. Which kinds of connection take
/// which way: `older_kinds_tests`.
#[test]
fn no_other_way_to_the_same_server_uses_what_one_account_agreed_to() {
    use crate::transport::{self, Patience, Service};
    use mailcraft_model::{Security, Server as MailServer};
    let authority = Authority::new("MailCraft Test Authority");
    let seen = Arc::new(Mutex::new(Vec::new()));
    let server = Server::start(noting(authority.server(&["localhost"]), &seen));
    refusing(&server);
    let port: u16 = server.url().split(':').nth(2).and_then(|rest| rest.split('/').next()).and_then(|port| port.parse().ok()).unwrap();
    let last = || seen.lock().unwrap().last().map(|(cbc, _)| *cbc);
    trusting(vec![authority.root()], || {
        let agreed = || {
            assert_eq!(get_as(&server.url(), "", OlderEncryption::Agreed).unwrap().status, 200);
            assert_eq!(last(), Some(true), "the account that agreed");
        };
        // Another Exchange account on the same host; JMAP, CalDAV and CardDAV.
        for older in [OlderEncryption::Ask, OlderEncryption::Never] {
            agreed();
            assert_eq!(get_as(&server.url(), "", older).unwrap().status, 200);
            assert_eq!(last(), Some(false), "{older:?}");
        }
        // IMAP, SMTP, and what goes to the web: encrypted from the start, and after STARTTLS.
        let at = |security| MailServer { host: "localhost".into(), port, security };
        for service in [Service::Imap, Service::Smtp, Service::Http] {
            agreed();
            drop(transport::open(&at(Security::Tls), service, &Patience::default()).unwrap());
            assert_eq!(last(), Some(false), "{service:?}");
            agreed();
            let (plain, host) = transport::open(&at(Security::None), service, &Patience::default()).unwrap();
            drop(transport::upgrade(plain, &host).unwrap());
            assert_eq!(last(), Some(false), "{service:?} after STARTTLS");
        }
        // Microsoft 365, Gmail, sign-ins and updates: a web request with nobody's settings.
        agreed();
        let url = Url::parse(&server.url()).unwrap();
        let ask = HttpRequest { method: "GET", headers: &[], body: None, patience: PATIENCE, max_body: 4096 };
        assert_eq!(http::request(&url, &ask).unwrap().status, 200);
        assert_eq!(last(), Some(false), "a web request");
    });
}
