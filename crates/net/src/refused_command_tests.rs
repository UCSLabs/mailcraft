// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The account check names the command a server refused (#1289), and nothing that went with it.
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};

use crate::{NetError, test_account};
use mailcraft_model::{Account, OAuth, OAuthProvider, SaslChoice, Security, Server};
use mailcraft_proto::smtp::Smtp;

const PASSWORD: &str = "invented-horse";

/// What a scripted server offers, and the one command it refuses, with `answer`.
#[derive(Clone)]
struct Script {
    /// The commands refused (`CAPABILITY`, `AUTH`…), a space between them.
    refuse: &'static str,
    /// What follows the tag (IMAP: `BAD invalid command`), or the whole reply (SMTP).
    answer: String,
    /// IMAP capabilities, or the lines of the EHLO reply.
    offers: &'static str,
}

/// Serve every connection by `script`.
fn server(script: Script, smtp: bool) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let script = script.clone();
            std::thread::spawn(move || if smtp { serve_smtp(stream, &script) } else { serve_imap(stream, &script) });
        }
    });
    port
}

fn read(reader: &mut BufReader<TcpStream>) -> Option<String> {
    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return None;
    }
    Some(line.trim_end().to_string())
}

fn write(reader: &mut BufReader<TcpStream>, text: &str) {
    let _ = reader.get_mut().write_all(format!("{text}\r\n").as_bytes());
}

fn serve_imap(stream: TcpStream, script: &Script) {
    let mut reader = BufReader::new(stream);
    write(&mut reader, "* OK ready");
    while let Some(line) = read(&mut reader) {
        let mut words = line.split(' ');
        let (tag, verb) = (words.next().unwrap_or_default().to_string(), words.next().unwrap_or_default().to_string());
        if script.refuse.split(' ').any(|refused| refused == verb) {
            write(&mut reader, &format!("{tag} {}", script.answer));
            continue;
        }
        if verb == "CAPABILITY" {
            write(&mut reader, &format!("* CAPABILITY IMAP4rev1 {}", script.offers));
        }
        // PLAIN without SASL-IR: the response comes after a go-ahead.
        if verb == "AUTHENTICATE" && line.split(' ').count() == 3 {
            write(&mut reader, "+ ");
            if read(&mut reader).is_none() {
                return;
            }
        }
        write(&mut reader, &format!("{tag} OK done"));
    }
}

fn serve_smtp(stream: TcpStream, script: &Script) {
    let mut reader = BufReader::new(stream);
    write(&mut reader, "220 ready");
    while let Some(line) = read(&mut reader) {
        let verb = line.split(' ').next().unwrap_or_default();
        // `HELO` is only asked after `EHLO` is refused.
        if verb == script.refuse || (script.refuse == "HELO" && verb == "EHLO") {
            write(&mut reader, &script.answer);
        } else if verb == "EHLO" {
            write(&mut reader, &format!("250-mx.example.org\r\n250 {}", script.offers));
        } else if line == "AUTH LOGIN" {
            // The user name is asked for, and `answer` is what follows it.
            write(&mut reader, "334 VXNlcm5hbWU6");
            if read(&mut reader).is_none() {
                return;
            }
            write(&mut reader, &script.answer);
        } else if verb == "AUTH" {
            write(&mut reader, "235 welcome");
        } else {
            write(&mut reader, "250 done");
        }
    }
}

fn account(imap: Option<u16>, smtp: Option<u16>, security: Security) -> Account {
    let server = |port: u16| Server { host: "127.0.0.1".into(), port, security };
    Account { email: "ada@example.org".into(), username: "ada".into(), incoming: imap.map(server), outgoing: smtp.map(server), ..Default::default() }
}

fn check(smtp: bool, refuse: &'static str, offers: &'static str, answer: &str, security: Security) -> NetError {
    let port = server(Script { refuse, offers, answer: answer.to_string() }, smtp);
    let account = if smtp { account(None, Some(port), security) } else { account(Some(port), None, security) };
    test_account(&account, PASSWORD).unwrap_err()
}

#[test]
fn a_refused_imap_command_is_named() {
    // (The command refused, what the server offers, the command that is told.)
    for (refuse, offers, security) in [
        ("CAPABILITY", "", Security::None),
        ("CAPABILITY", "", Security::StartTls),
        ("LOGIN", "", Security::None),
        ("AUTHENTICATE", "AUTH=PLAIN SASL-IR", Security::None),
    ] {
        let error = check(false, refuse, offers, "BAD invalid command", security);
        assert_eq!(error.to_string(), format!("the server refused the IMAP command {refuse}: invalid command"), "{refuse} {security:?}");
    }
    // A `NO` as well, where it isn't a refused password.
    let error = check(false, "CAPABILITY", "", "NO not now", Security::None);
    assert_eq!(error.to_string(), "the server refused the IMAP command CAPABILITY: not now");
    // And one to a sign-in that is only out of service for now.
    let error = check(false, "LOGIN", "", "NO [UNAVAILABLE] not now", Security::None);
    assert_eq!(error.to_string(), "the server refused the IMAP command LOGIN: [UNAVAILABLE] not now");
}

#[test]
fn a_refused_smtp_command_is_named() {
    for (refuse, offers, security, answer) in [
        ("EHLO", "SIZE", Security::None, "421 invalid command"),
        ("HELO", "SIZE", Security::None, "500 invalid command"),
        ("STARTTLS", "STARTTLS", Security::StartTls, "502 invalid command"),
        // (A temporary refusal of the sign-in: a permanent one is a refused password.)
        ("AUTH", "AUTH PLAIN", Security::None, "454 invalid command"),
    ] {
        let error = check(true, refuse, offers, answer, security);
        assert_eq!(error.to_string(), format!("the server refused the SMTP command {refuse}: {answer}"), "{refuse}");
    }
}

#[test]
fn a_refused_token_sign_in_is_named() {
    let port = server(Script { refuse: "AUTHENTICATE", offers: "AUTH=XOAUTH2 SASL-IR", answer: "BAD invalid command".into() }, false);
    let oauth = OAuth { provider: OAuthProvider::Custom, mechanism: SaslChoice::XOAuth2, ..OAuth::default() };
    let account = Account { oauth: Some(oauth), ..account(Some(port), None, Security::None) };
    let error = test_account(&account, "invented.token").unwrap_err();
    assert_eq!(error.to_string(), "the server refused the IMAP command AUTHENTICATE: invalid command");

    let port = server(Script { refuse: "AUTH", offers: "AUTH XOAUTH2", answer: "454 invalid command".into() }, true);
    let account = Account { oauth: account.oauth, ..self::account(None, Some(port), Security::None) };
    let error = test_account(&account, "invented.token").unwrap_err();
    assert_eq!(error.to_string(), "the server refused the SMTP command AUTH: 454 invalid command");
}

#[test]
fn a_refused_later_line_of_a_sign_in_is_named_auth() {
    let error = check(true, "", "AUTH LOGIN", "454 invalid command", Security::None);
    assert_eq!(error.to_string(), "the server refused the SMTP command AUTH: 454 invalid command");
}

#[test]
fn a_refused_fallback_to_login_is_named_login() {
    // Without SASL-IR the refusal comes before the password goes out, so LOGIN is tried.
    let error = check(false, "AUTHENTICATE LOGIN", "AUTH=PLAIN", "BAD invalid command", Security::None);
    assert_eq!(error.to_string(), "the server refused the IMAP command LOGIN: invalid command");
}

#[test]
fn a_refused_sign_in_never_shows_the_password() {
    let base64 = mailcraft_charset::base64::STANDARD.encode(format!("\0ada\0{PASSWORD}"));
    // (A server that writes back the secrets it was sent: LOGIN sends the password, PLAIN both.)
    let (login, plain) = (PASSWORD.to_string(), format!("{PASSWORD} {base64}"));
    for (smtp, refuse, offers, status, command) in [
        (false, "LOGIN", "", "NO", None),
        (false, "LOGIN", "", "BAD", Some("LOGIN")),
        (false, "AUTHENTICATE", "AUTH=PLAIN SASL-IR", "NO", None),
        (false, "AUTHENTICATE", "AUTH=PLAIN SASL-IR", "BAD", Some("AUTHENTICATE")),
        (true, "AUTH", "AUTH PLAIN", "454", Some("AUTH")),
        (true, "AUTH", "AUTH PLAIN", "535", None),
    ] {
        let echo = if refuse == "LOGIN" { &login } else { &plain };
        let error = check(smtp, refuse, offers, &format!("{status} {echo}"), Security::None);
        let said = format!("{error} {error:?}");
        for private in [PASSWORD, base64.as_str(), "ada"] {
            assert!(!said.contains(private), "{refuse} {status}: {said}");
        }
        match command {
            Some(command) => {
                assert!(matches!(&error, NetError::Refused { command: told, .. } if *told == command), "{error:?}");
                assert!(!error.is_refused_sign_in());
            }
            // A refused password stays one, so the window keeps its advice for it.
            None => assert!(error.is_refused_sign_in(), "{error:?}"),
        }
    }
}

#[test]
fn a_hostile_refusal_stays_on_one_line_and_capped() {
    let long = format!("BAD invalid\tcommand \u{7} {}", "é".repeat(5_000));
    let text = check(false, "CAPABILITY", "", &long, Security::None).to_string();
    assert!(text.starts_with("the server refused the IMAP command CAPABILITY: invalid command é"), "{text}");
    assert!(text.ends_with('…') && text.chars().count() < 400, "{}", text.chars().count());
    assert!(!text.contains(char::is_control), "{text:?}");

    // A reply of many lines is told as one.
    let many = "500-one\r\n500-two\r\n500 three";
    let text = check(true, "HELO", "", many, Security::None).to_string();
    assert_eq!(text, "the server refused the SMTP command HELO: 500 one two three");
}

#[test]
fn a_refused_greeting_names_no_command() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let _ = stream.write_all(b"554 no service\r\n");
        }
    });
    let error = test_account(&account(None, Some(port), Security::None), PASSWORD).unwrap_err();
    assert_eq!(error.to_string(), "the server said: 554 no service");
}

/// A server's replies, read in turn; what is sent to it is let go.
struct Replies(std::io::Cursor<Vec<u8>>);

impl std::io::Read for Replies {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(out)
    }
}

impl Write for Replies {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_refused_second_greeting_keeps_the_first_command() {
    // The domain is refused as a name for good (`HELO`), the literal for now (`EHLO`).
    let mut smtp = Smtp::resume(Replies(std::io::Cursor::new(b"550 bad name\r\n550 bad name\r\n450 later\r\n".to_vec())));
    let mut refused = None;
    let error = crate::send::greet(&mut smtp, "example.org", &mut refused).unwrap_err();
    assert_eq!(error.to_string(), "the server said: 550 bad name");
    assert_eq!(refused, Some("HELO"));
}
