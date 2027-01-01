// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the host says went wrong with a mail server (#872), from a real check and a real Send/Receive
//! against a small IMAP server on this machine: in English and German, and the same as
//! `mailcraft_host::answers`, which the window's tests show.

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};

use mailcraft_host::answers;
use mailcraft_i18n::{Lang, Text};
use mailcraft_model::sync::{SyncRequest, SyncResult};
use mailcraft_model::{Account, Security, Server};

/// An IMAP server on this machine that says it can do `capabilities` and refuses every sign-in,
/// saying `refusal`. Its port.
fn imap_server(capabilities: &'static str, refusal: &'static str) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming().take(8) {
            let Ok(stream) = stream else { return };
            std::thread::spawn(move || serve(stream, capabilities, refusal));
        }
    });
    port
}

fn serve(stream: TcpStream, capabilities: &str, refusal: &str) {
    let mut out = stream.try_clone().unwrap();
    if out.write_all(format!("* OK [CAPABILITY {capabilities}] ready\r\n").as_bytes()).is_err() {
        return;
    }
    for line in BufReader::new(stream).lines() {
        let Ok(line) = line else { return };
        let (tag, rest) = line.split_once(' ').unwrap_or((&line, ""));
        let verb = rest.split(' ').next().unwrap_or_default().to_ascii_uppercase();
        let reply = match verb.as_str() {
            "CAPABILITY" => format!("* CAPABILITY {capabilities}\r\n{tag} OK done\r\n"),
            "LOGOUT" => format!("* BYE bye\r\n{tag} OK done\r\n"),
            "LOGIN" => format!("{tag} NO {refusal}\r\n"),
            _ => format!("{tag} BAD what\r\n"),
        };
        if out.write_all(reply.as_bytes()).is_err() || verb == "LOGOUT" {
            return;
        }
    }
}

/// An account whose incoming server is the one on this port.
fn account_at(port: u16) -> Account {
    Account {
        email: "noor@lumen.example".into(),
        username: "noor".into(),
        incoming: Some(Server { host: "127.0.0.1".into(), port, security: Security::None }),
        ..Default::default()
    }
}

/// What the host's check of an account says of a server that announces `LOGINDISABLED`.
fn no_password_here() -> Text {
    let port = imap_server("IMAP4rev1 LOGINDISABLED", "never asked");
    mailcraft_net::test_account(&account_at(port), "invented-password").unwrap_err().said()
}

/// What the host's check of an account says of a server that refuses the sign-in with `reason`.
fn refused_with(reason: &'static str) -> Text {
    let port = imap_server("IMAP4rev1", reason);
    mailcraft_net::test_account(&account_at(port), "invented-password").unwrap_err().said()
}

/// What a Send/Receive of the account on this port comes back with.
fn synced(port: u16) -> SyncResult {
    mailcraft_net::sync(&SyncRequest { account: account_at(port), password: "invented-password".into(), ..Default::default() })
}

#[test]
fn the_check_of_an_account_says_why_in_german() {
    let refusal = refused_with("Basic authentication is disabled.");
    assert_eq!(refusal.to_string(), "sign-in failed: Basic authentication is disabled.");
    assert_eq!(refusal.in_lang(Lang::German), "Anmeldung fehlgeschlagen: Basic authentication is disabled.");
    let here = no_password_here();
    assert_eq!(here.to_string(), "sign-in failed: the server doesn't take a password on this connection");
    assert_eq!(here.in_lang(Lang::German), "Anmeldung fehlgeschlagen: Der Server nimmt über diese Verbindung kein Passwort an");
}

#[test]
fn the_answers_the_window_s_tests_are_given_are_the_ones_a_server_brings() {
    let reason = "Basic authentication is disabled.";
    assert_eq!(answers::takes_no_password(), no_password_here());
    assert_eq!(answers::refused(reason), refused_with(reason));
    // (Whose account it was, where its server stood and how long each part took are the run's own.)
    let whole = |result: SyncResult| SyncResult { email: String::new(), server: String::new(), timings: Default::default(), ..result };
    assert_eq!(answers::synced_where_no_password_is_taken(), whole(synced(imap_server("IMAP4rev1 LOGINDISABLED", "never asked"))));
    assert_eq!(answers::synced_with_a_refusal(reason), whole(synced(imap_server("IMAP4rev1", reason))));
}
