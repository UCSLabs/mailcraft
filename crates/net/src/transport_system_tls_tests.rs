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
    // The first connection is closed at once, as an old server that has no suite in common does;
    // the look's own connection is then held without a word.
    let (server, _) = serving(|n, peer| if n == 0 { drop(peer) } else { silent(peer) });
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
    // Where the owner could be asked, the system's TLS is tried on a connection of its own (Windows).
    let (server, connections) = serving(|_, peer| drop(peer));
    assert!(matches!(open_with(&server, Service::Http, &brief(), Some(settings(OlderEncryption::Ask))), Err(NetError::Tls { .. })));
    assert_eq!(settled(&connections), if cfg!(windows) { 2 } else { 1 });
}
