// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What kind of trouble a mail server gave, from real connections to this machine. Every name and
//! password is invented.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::time::Duration;

use mailcraft_model::{Account, Security, Server};
use mailcraft_proto::ProtoError;

use crate::fake::{Fake, ImapWorld, SmtpWorld};
use crate::transport::Patience;
use crate::{NetError, ServerFault, test_account};

const USER: &str = "ada@example.org";
const PASSWORD: &str = "invented-horse";

fn at(host: &str, port: u16, security: Security) -> Option<Server> {
    Some(Server { host: host.into(), port, security })
}

fn incoming(server: Option<Server>) -> Account {
    Account { email: USER.into(), username: USER.into(), incoming: server, ..Default::default() }
}

fn check(account: &Account) -> NetError {
    test_account(account, PASSWORD).expect_err("the check went well")
}

#[test]
fn a_server_that_is_not_there_is_told_from_a_name_that_is_not() {
    // (A port of this machine that was free a moment ago.)
    let closed = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let refused = check(&incoming(at("127.0.0.1", closed, Security::None)));
    assert_eq!((refused.fault(), refused.reason().to_string().as_str()), (ServerFault::ConnectionRefused, "the server refused the connection"));
    // (A label no name may have, so nobody is asked for it.)
    let unknown = check(&incoming(at(&format!("{}.example", "a".repeat(80)), 993, Security::Tls)));
    assert_eq!(unknown.fault(), ServerFault::NameNotFound, "{unknown:?}");
}

#[test]
fn a_server_that_says_nothing_did_not_answer() {
    // It takes the connection (the system does) and says nothing.
    let silent = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    let brief = Patience { io: Duration::from_millis(200), ..Patience::default() };
    let account = Account { outgoing: at("127.0.0.1", port, Security::None), ..incoming(at("127.0.0.1", port, Security::None)) };
    let Err(imap) = crate::sync::open_imap_attempt(&account, PASSWORD, &brief, None, None, &mut None, &mut None) else { panic!("signed in") };
    let Err(smtp) = crate::send::open_smtp_noting(&account, PASSWORD, &brief, None, true, &mut None) else { panic!("signed in") };
    assert_eq!((imap.fault(), smtp.fault()), (ServerFault::NoAnswer, ServerFault::NoAnswer), "{imap:?} {smtp:?}");
    let unanswered = NetError::Connect { host: "mail.example.org".into(), reason: mailcraft_i18n::said!("the server didn't answer") };
    assert_eq!(unanswered.fault(), ServerFault::NoAnswer);
    // Nor did one that goes silent once it has the password; one that is busy then did.
    for silent in [imap, smtp] {
        let NetError::Proto(e) = silent else { panic!("{silent:?}") };
        assert_eq!(NetError::Proto(e.after_password(true)).fault(), ServerFault::NoAnswer);
    }
    assert_eq!(NetError::Proto(ProtoError::SignInBusy("try again later".into())).fault(), ServerFault::Other);
    // A server that hangs up answered, in its way.
    let gone = NetError::Proto(ProtoError::Io("the server closed the connection".into()));
    assert_eq!(gone.fault(), ServerFault::Other);
}

#[test]
fn no_encryption_to_be_had_is_not_a_wrong_password() {
    let smtp = Fake::smtp(SmtpWorld { user: USER.into(), password: PASSWORD.into(), auth: true, ..Default::default() });
    let to = |security| Account { outgoing: at("localhost", smtp.port, security), ..incoming(None) };
    // No STARTTLS offered, and a server that speaks no TLS at all.
    let plain = check(&to(Security::StartTls));
    assert_eq!((plain.fault(), plain.reason().to_string().as_str()), (ServerFault::NotSecure, "the server doesn't offer STARTTLS"));
    assert_eq!(check(&to(Security::Tls)).fault(), ServerFault::NotSecure);
}

#[test]
fn a_refused_starttls_is_no_secure_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut out = stream.try_clone().unwrap();
        out.write_all(b"220 mail.example.org\r\n").unwrap();
        for line in BufReader::new(stream).lines() {
            let reply: &[u8] = match line.unwrap_or_default().split(' ').next() {
                Some("EHLO") => b"250-mail.example.org\r\n250 STARTTLS\r\n",
                Some("STARTTLS") => b"454 TLS temporarily unavailable\r\n",
                _ => return,
            };
            out.write_all(reply).unwrap();
        }
    });
    let refused = check(&Account { outgoing: at("127.0.0.1", port, Security::StartTls), ..incoming(None) });
    server.join().unwrap();
    assert_eq!(refused.fault(), ServerFault::NotSecure, "{refused:?}");
    assert!(refused.reason().to_string().contains("TLS temporarily unavailable"), "{refused:?}");
}

#[test]
fn a_sign_in_turned_away_is_the_password_only_when_the_server_says_so() {
    let imap = Fake::imap(ImapWorld { user: USER.into(), password: PASSWORD.into(), ..Default::default() });
    let account = incoming(at("127.0.0.1", imap.port, Security::None));
    let answers = |reply: &str| {
        imap.world().password_replies = vec![reply.into(), reply.into()];
        let e = check(&account);
        (e.fault(), e.reason().to_string())
    };
    assert_eq!(answers("NO [AUTHENTICATIONFAILED] Invalid credentials").0, ServerFault::SignInRefused);
    let (unclear, reason) = answers("NO LOGIN failed.");
    assert_eq!(unclear, ServerFault::SignInUnclear);
    assert!(reason.contains("LOGIN failed.") && !reason.starts_with("sign-in failed"), "{reason}");
    let (busy, reason) = answers("NO [LIMIT] LOGIN Rate limit hit");
    assert_eq!(busy, ServerFault::Other);
    assert!(reason.contains("Rate limit hit"), "{reason}");
}
