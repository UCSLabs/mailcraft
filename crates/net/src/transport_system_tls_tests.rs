// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! #1881: the owner's answer about older encryption is one connection's setting, the system's
//! TLS gets no more of the handshake's time than rustls would, and nor does the look at whether it
//! would speak to a server.

use std::net::TcpListener;
use std::sync::atomic::AtomicUsize;

use super::*;

/// The settings of a connection whose account's owner said `older`.
fn settings(older: OlderEncryption) -> Tls {
    let (config, verifier) = crate::tls::pinned_config(None).unwrap();
    Tls::new(config, verifier, older)
}

/// A server on this machine, said to speak TLS, that does with its `n`th connection what `serve`
/// says (each on a thread of its own); and how many connections it has had.
fn serving(serve: impl Fn(usize, TcpStream) + Send + Sync + 'static) -> (Server, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let counted = Arc::new(AtomicUsize::new(0));
    let tally = counted.clone();
    let serve = Arc::new(serve);
    std::thread::spawn(move || {
        for peer in listener.incoming().flatten() {
            let n = tally.fetch_add(1, Ordering::SeqCst);
            let serve = serve.clone();
            std::thread::spawn(move || serve(n, peer));
        }
    });
    (Server { host: "127.0.0.1".into(), port, security: Security::Tls }, counted)
}

/// How many connections a server has had, once those under way have been taken.
fn settled(connections: &AtomicUsize) -> usize {
    std::thread::sleep(Duration::from_millis(300));
    connections.load(Ordering::SeqCst)
}

/// Holds a connection, saying nothing, for longer than any test waits.
fn silent(peer: TcpStream) {
    std::thread::sleep(Duration::from_secs(20));
    drop(peer);
}

fn brief() -> Patience {
    Patience { handshake: Duration::from_millis(300), ..Patience::default() }
}

#[test]
fn an_agreed_handshake_gets_no_more_time_than_it_is_given() {
    let (quiet, _) = serving(|_, peer| silent(peer));
    let started = Instant::now();
    assert!(matches!(open_with(&quiet, Service::Http, &brief(), Some(settings(OlderEncryption::Agreed))), Err(NetError::Tls { .. })));
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}

#[test]
fn the_look_at_whether_the_system_s_tls_would_do_gets_only_the_time_that_is_left() {
    // The first two connections are closed at once, as an old server that has no suite in common does;
    // the look's own connection is then held without a word.
    let (server, _) = serving(|n, peer| if n < 2 { drop(peer) } else { silent(peer) });
    let started = Instant::now();
    assert!(matches!(open_with(&server, Service::Http, &brief(), Some(settings(OlderEncryption::Ask))), Err(NetError::Tls { .. })));
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}

#[test]
fn a_connection_whose_owner_could_not_be_asked_is_never_looked_at_again() {
    for tls in [None, Some(settings(OlderEncryption::Never))] {
        let (server, connections) = serving(|_, peer| drop(peer));
        assert!(matches!(open_with(&server, Service::Http, &brief(), tls), Err(NetError::Tls { .. })));
        assert_eq!(settled(&connections), 1, "no second connection");
    }
    // Where the owner could be asked, the usual way is tried once more, and then the system's TLS,
    // each on a connection of its own (Windows).
    let (server, connections) = serving(|_, peer| drop(peer));
    assert!(matches!(open_with(&server, Service::Http, &brief(), Some(settings(OlderEncryption::Ask))), Err(NetError::Tls { .. })));
    assert_eq!(settled(&connections), if cfg!(windows) { 3 } else { 1 }, "the usual way once more, then the look");
}

/// The first record of a TLS 1.2 server that chose `suite`, with a session id of `session` octets.
fn hello(suite: u16, session: u8) -> Vec<u8> {
    let mut bytes = vec![22, 3, 3, 0, 80, 2, 0, 0, 76, 3, 3];
    bytes.extend([7; 32]);
    bytes.push(session);
    bytes.extend(vec![9; usize::from(session)]);
    bytes.extend(suite.to_be_bytes());
    bytes.push(0);
    bytes
}

#[test]
fn only_a_suite_rustls_leaves_out_is_older_encryption() {
    // TLS_ECDHE_RSA_WITH_AES_256_CBC_SHA384, TLS_RSA_WITH_AES_128_CBC_SHA and
    // TLS_RSA_WITH_AES_256_GCM_SHA384 (no forward secrecy).
    for older in [0xc028, 0x002f, 0x009d] {
        for session in [0, 32] {
            assert_eq!(suite_chosen(&hello(older, session)), Some(older));
        }
        assert!(!spoken_by_rustls(older) && older_but_aes(older), "{older:04x}");
    }
    // TLS_ECDHE_RSA_WITH_AES_256_GCM_SHA384 and TLS_ECDHE_ECDSA_WITH_AES_128_GCM_SHA256.
    for newer in [0xc030, 0xc02b] {
        assert_eq!(suite_chosen(&hello(newer, 32)), Some(newer));
        assert!(spoken_by_rustls(newer) && older_but_aes(newer), "{newer:04x}");
    }
    // 3DES, RC4, NULL and TLS 1.3's own numbers are nothing the owner said yes to.
    for never in [0x000a, 0xc012, 0x0016, 0x0005, 0xc011, 0x003b, 0x0000, 0x1301] {
        assert!(!older_but_aes(never), "{never:04x}");
    }
    // An alert, nothing, and one cut short at any place say nothing.
    assert_eq!(suite_chosen(&[21, 3, 3, 0, 2, 2, 40]), None);
    let whole = hello(0xc028, 32);
    for end in 0..whole.len() - 1 {
        assert_eq!(suite_chosen(whole.get(..end).unwrap()), None, "{end}");
    }
}

/// #2934 review: one closed connection is no evidence. The next one, made the usual way, works, and
/// the owner is asked nothing; and a server that closes every one is not said to offer older
/// encryption either.
#[cfg(windows)]
#[test]
fn a_connection_closed_once_or_always_is_not_older_encryption() {
    let (server, connections) = serving(|_, peer| drop(peer));
    let ended = open_with(&server, Service::Http, &brief(), Some(settings(OlderEncryption::Ask)));
    assert!(matches!(ended, Err(NetError::Tls { .. })));
    assert_eq!(settled(&connections), 3);
}

/// The certificate of `wrong.example`, signed by itself, whose key nobody has.
#[cfg(windows)]
const WRONG: &str = "\
     MIIDLTCCAhWgAwIBAgIUVQhF2bDz0y9hHFA77Hm7bB+PqhAwDQYJKoZIhvcNAQELBQAwGDEWMBQGA1UEAwwNd3JvbmcuZXhhbXBsZTAgFw0yNjEyMjkxMzA2\
     MDdaGA8yMTI2MTIwNTEzMDYwN1owGDEWMBQGA1UEAwwNd3JvbmcuZXhhbXBsZTCCASIwDQYJKoZIhvcNAQEBBQADggEPADCCAQoCggEBAIhx24Y38ayRPno+\
     cLpHExlHV8nyVqUz4VodTXJ74U4r+Mrjcnjkw35UnPkf8J5R1NEBCKwxJoPE3LBVopA2/hvG8/mpBvJdSKmq4AKR4kt4U1NGERkXX9rqQw3p6J63i+A48bqC\
     NgTJexuTAoEZ1gUVg3KYm+GdK49oD0fzyauvduDpDazHBM7V9bMNwkWJdz5Qkw8HHM5xge5Zn3Qszi07quCOJIxhnXEg3nO/CpAP76XAZCl7bfM/fXfIJu2B\
     dT/z9gYD+ynMmlPg1yUr6Z4JlSqoveo7SFnxZhFBvCOi1Hglwsd9HCnpoqcg/zBU5QN5hFXxDo7YptZy6eJRok8CAwEAAaNtMGswHQYDVR0OBBYEFPELthSZ\
     lON9AFMj1C09fn+aYJkqMB8GA1UdIwQYMBaAFPELthSZlON9AFMj1C09fn+aYJkqMA8GA1UdEwEB/wQFMAMBAf8wGAYDVR0RBBEwD4INd3JvbmcuZXhhbXBs\
     ZTANBgkqhkiG9w0BAQsFAAOCAQEAgQnDxiy6MeiMauJ0xOfGH1QN+4336SzNt2JIZvp0QOiv31eLXWV49Nv+kAKLmtH/SF17dK4SDbT0TLxFjizSaR4VqwsX\
     jS4qUKIGNjuW4DHUNpXPII1xn5LC07JrDgLslr6TFsoEczdnb2NpxGq0PUCFnE3X1VuedRZU4zNyNIsY1qtF5k8g+DRaoHpMle3qhcxGnioRt+06JUjktMTw\
     0OoebFY5p0AUfgO5kPayPHgPISlkAnaRpx5DQfTlm09A5P4m0A03s6E8XzBnZkOILhoG1TXoye5UI6eQpMjWlaAfAkn1g3JIiKEtOW14K65BufJauvL72NZ0\
     aq/Mgakjiw==";

/// A check of a certificate that takes any, and counts how often it was asked.
#[cfg(windows)]
#[derive(Debug)]
struct Check {
    asked: AtomicUsize,
}

#[cfg(windows)]
impl ServerCertVerifier for Check {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Err(rustls::CertificateError::BadSignature.into())
    }

    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        Err(rustls::CertificateError::BadSignature.into())
    }

    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        vec![rustls::SignatureScheme::RSA_PKCS1_SHA256]
    }
}

/// Answers the system's TLS as somebody on the network can: TLS 1.2 with
/// TLS_RSA_WITH_AES_128_CBC_SHA, and a certificate whose key they haven't, up to where the key is
/// needed. Then it waits for what the client says to that, and ends the connection.
#[cfg(windows)]
fn impostor(mut peer: TcpStream) {
    let certificate = mailcraft_charset::base64::STANDARD.decode(WRONG).unwrap();
    let three = |n: usize| u32::try_from(n).unwrap().to_be_bytes()[1..].to_vec();
    let mut says = vec![2, 0, 0, 38, 3, 3];
    says.extend([7; 32]);
    says.extend([0, 0x00, 0x2f, 0]);
    says.push(11);
    says.extend(three(certificate.len() + 6));
    says.extend(three(certificate.len() + 3));
    says.extend(three(certificate.len()));
    says.extend(&certificate);
    says.extend([14, 0, 0, 0]);
    let mut record = vec![22, 3, 3];
    record.extend(u16::try_from(says.len()).unwrap().to_be_bytes());
    record.extend(says);
    let mut heard = [0; 4096];
    let _ = peer.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = peer.read(&mut heard);
    let _ = peer.write_all(&record);
    let _ = peer.read(&mut heard);
}

/// #2934 review: whoever cuts two connections and answers the third with older encryption brings no
/// question up, not even with a certificate the check would take (the server's own can be shown by
/// anybody): without its key the handshake never ends, and the certificate is looked at only then.
#[cfg(windows)]
#[test]
fn somebody_on_the_network_can_not_bring_the_question_up() {
    let (server, connections) = serving(|n, peer| if n < 2 { drop(peer) } else { impostor(peer) });
    let (config, _) = crate::tls::pinned_config(None).unwrap();
    let check = Arc::new(Check { asked: AtomicUsize::new(0) });
    let patience = Patience { handshake: Duration::from_secs(10), ..Patience::default() };
    let ended = open_with(&server, Service::Http, &patience, Some(Tls::new(config, check.clone(), OlderEncryption::Ask)));
    assert!(matches!(ended, Err(NetError::Tls { .. })), "the owner is asked nothing");
    assert_eq!(settled(&connections), 3, "the system's TLS was tried");
    assert_eq!(check.asked.load(Ordering::SeqCst), 0, "the handshake never came to its end");
}

/// A watched read of a system TLS connection lets Schannel read the socket once (#1881): a
/// second read in the same call, which it makes while a record is not yet whole, is told the
/// socket gave up and leaves what is still to come where it is, so that the watcher is asked
/// between them. Unwatched, it reads as it likes.
#[cfg(windows)]
#[test]
fn a_watched_system_read_reads_the_socket_once() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (server, _) = listener.accept().unwrap();
    let mut within = system_tls::Within::new(server, None, Duration::from_secs(5));
    client.write_all(b"a").unwrap();
    within.reads_left = Some(1);
    let mut buf = [0u8; 8];
    assert_eq!(within.read(&mut buf).unwrap(), 1);
    client.write_all(b"b").unwrap();
    let started = Instant::now();
    assert_eq!(within.read(&mut buf).unwrap_err().kind(), ErrorKind::TimedOut);
    assert!(started.elapsed() < Duration::from_secs(1), "{:?}", started.elapsed());
    within.reads_left = None;
    assert_eq!(within.read(&mut buf).unwrap(), 1);
    assert_eq!(buf[0], b'b');
}

/// #2934 review: an account that may use older encryption tries the usual way first, and again after
/// a while, so a server that has learnt better gets it back.
#[test]
fn the_usual_way_is_tried_first_and_again_after_a_while() {
    let refused = Refused(std::sync::Mutex::new(Vec::new()));
    let at = |port: u16| std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let now = Instant::now();
    assert!(refused.usual_way_due(&at(1), now));
    refused.note(at(1), now);
    assert!(!refused.usual_way_due(&at(1), now) && refused.usual_way_due(&at(2), now), "of that server alone");
    assert!(refused.usual_way_due(&at(1), now + USUAL_WAY_AGAIN));
    // Bounded, the oldest gone first; noted again is noted once.
    for port in 2..=MAX_REFUSED as u16 + 1 {
        refused.note(at(port), now);
        refused.note(at(port), now);
    }
    assert_eq!(refused.0.lock().unwrap().len(), MAX_REFUSED);
    assert!(refused.usual_way_due(&at(1), now) && !refused.usual_way_due(&at(2), now));
}
