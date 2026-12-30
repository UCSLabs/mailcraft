// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! The ManageSieve client against scripted servers.

use super::*;
use crate::script::{Broken, Script};
use mailcraft_charset::base64::STANDARD;

const GREETING: &str = "\"IMPLEMENTATION\" \"Example Sieve 1.0\"\r\n\"SASL\" \"PLAIN OAUTHBEARER xoauth2\"\r\n\"SIEVE\" \"fileinto Vacation imap4flags date relational copy\"\r\n\"STARTTLS\"\r\n\"VERSION\" \"1.0\"\r\n\"MAXREDIRECTS\" \"4\"\r\n\"OWNER\" \"ada@example.org\"\r\nOK \"Ready.\"\r\n";

/// A session past the greeting with `server`'s answers after it; the script, to look at what was sent.
fn session(server: &str, f: impl FnOnce(&mut ManageSieve<&mut Script>)) -> Script {
    let mut s = Script::new(format!("{GREETING}{server}"));
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    f(&mut sieve);
    drop(sieve);
    s
}

fn rejected<T: std::fmt::Debug>(r: Result<T, ProtoError>) -> String {
    match r {
        Err(ProtoError::Rejected(text)) => text.to_string(),
        other => panic!("expected a refusal, got {other:?}"),
    }
}

#[test]
fn the_greeting_says_what_the_server_can_do() {
    let mut caps = Capabilities::default();
    session("", |sieve| caps = sieve.capabilities().clone());
    assert_eq!(
        caps,
        Capabilities {
            implementation: "Example Sieve 1.0".into(),
            sasl: vec!["PLAIN".into(), "OAUTHBEARER".into(), "XOAUTH2".into()],
            extensions: ["fileinto", "vacation", "imap4flags", "date", "relational", "copy"].map(String::from).to_vec(),
            starttls: true,
            version: Some("1.0".into()),
            max_redirects: Some(4),
        }
    );
    assert!(caps.has_extension("VACATION") && !caps.has_extension("include"));
    assert!(caps.offers("xoauth2") && !caps.offers("LOGIN"));
}

#[test]
fn a_greeting_that_isnt_one_is_refused() {
    for server in ["* OK IMAP4rev1 ready\r\n", "220 smtp.example.org ESMTP\r\n", "HELLO\r\n"] {
        let err = ManageSieve::connect(Script::new(server)).unwrap_err();
        assert_eq!(err, ProtoError::Protocol(said!("the server didn't greet like a ManageSieve server")), "{server:?}");
    }
    let err = ManageSieve::connect(Script::new("NO \"go away\"\r\n")).unwrap_err();
    assert!(matches!(&err, ProtoError::Protocol(why) if why.to_string().contains("go away")), "{err:?}");
    let err = ManageSieve::connect(Script::new("\"SASL\" \"PLAIN\"\r\nBYE \"too busy\"\r\n")).unwrap_err();
    assert!(matches!(&err, ProtoError::Io(why) if why.to_string().contains("too busy")), "{err:?}");
}

#[test]
fn starttls_hands_the_stream_back_and_the_capabilities_are_read_again() {
    let mut s = Script::new(format!("{GREETING}OK \"Begin TLS negotiation now.\"\r\n"));
    let sieve = ManageSieve::connect(&mut s).unwrap();
    let stream = sieve.starttls().unwrap();
    assert!(stream.sent().ends_with("STARTTLS\r\n"));
    // After the handshake: what the server says now is all that counts (no STARTTLS any more).
    let mut s = Script::new("\"SASL\" \"PLAIN\"\r\n\"SIEVE\" \"vacation\"\r\nOK\r\n");
    let sieve = ManageSieve::after_starttls(&mut s).unwrap();
    assert!(!sieve.capabilities().starttls);
    assert_eq!(sieve.capabilities().sasl, ["PLAIN"]);
}

#[test]
fn bytes_slipped_in_before_tls_are_refused() {
    let mut s = Script::whole(format!("{GREETING}OK \"go\"\r\n\"SASL\" \"PLAIN\"\r\n"));
    let sieve = ManageSieve::connect(&mut s).unwrap();
    assert_eq!(sieve.starttls().unwrap_err(), ProtoError::Protocol(said!("the server sent data before the secure connection started")));
}

#[test]
fn a_refused_starttls_is_an_error() {
    let mut s = Script::new(format!("{GREETING}NO \"not today\"\r\n"));
    let sieve = ManageSieve::connect(&mut s).unwrap();
    assert_eq!(rejected(sieve.starttls()), "not today");
}

#[test]
fn plain_sends_the_user_and_password_in_one_go() {
    let mut s = Script::new(format!("{GREETING}OK \"Logged in.\"\r\n"));
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    sieve.authenticate_plain("ada@example.org", "hunter2").unwrap();
    assert!(sieve.is_authenticated());
    let payload = STANDARD.encode("\0ada@example.org\0hunter2");
    assert!(s.sent().ends_with(&format!("AUTHENTICATE \"PLAIN\" \"{payload}\"\r\n")), "{}", s.sent());
}

#[test]
fn a_refused_password_is_a_sign_in_error_that_doesnt_repeat_it() {
    let payload = STANDARD.encode("\0ada@example.org\0hunter2");
    let mut s = Script::new(format!("{GREETING}NO (AUTH-TOO-WEAK) \"bad password hunter2 {payload}\"\r\n"));
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    let err = sieve.authenticate_plain("ada@example.org", "hunter2").unwrap_err();
    let said = err.to_string();
    assert!(matches!(err, ProtoError::Auth(_)), "{err:?}");
    assert!(said.contains("bad password") && !said.contains("hunter2") && !said.contains(&payload), "{said}");
}

#[test]
fn a_password_is_never_sent_to_a_server_that_doesnt_take_one() {
    let mut s = Script::new("\"SASL\" \"OAUTHBEARER\"\r\nOK\r\n");
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    assert_eq!(
        sieve.authenticate_plain("ada@example.org", "hunter2").unwrap_err(),
        ProtoError::SignInBusy(said!("the server offers no way to sign in with a password"))
    );
    // Refused before anything was sent to that server.
    drop(sieve);
    assert!(s.sent().is_empty(), "{}", s.sent());
    let mut s = Script::new("\"SASL\" \"PLAIN\"\r\nOK\r\n");
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    assert!(matches!(sieve.authenticate_token("ada@example.org", "tok"), Err(ProtoError::Unsent(_))));
    for (user, password) in [("", "pw"), ("ada", ""), ("a\0da", "pw"), ("ada", "p\0w")] {
        assert!(matches!(sieve.authenticate_plain(user, password), Err(ProtoError::Unsent(_))), "{user:?}");
    }
    assert!(!s.sent().contains("AUTHENTICATE"), "{}", s.sent());
}

#[test]
fn a_question_after_plain_is_cancelled() {
    let mut s = Script::new(format!("{GREETING}\"cXVlc3Rpb24=\"\r\nNO \"cancelled\"\r\n"));
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    let err = sieve.authenticate_plain("ada@example.org", "hunter2").unwrap_err();
    assert_eq!(err, ProtoError::Auth(said!("the server asked for more than a user name and password")));
    assert!(s.sent().ends_with("\"*\"\r\n"), "{}", s.sent());
}

#[test]
fn oauthbearer_is_preferred_and_a_refusal_is_answered_with_control_a() {
    let mut s = Script::new(format!("{GREETING}{{8}}\r\neyJ9Ig==\r\nNO \"invalid token\"\r\n"));
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    let err = sieve.authenticate_token("ada@example.org", "tok.en").unwrap_err();
    assert!(matches!(&err, ProtoError::Auth(why) if why.to_string() == "invalid token"), "{err:?}");
    let sent = s.sent();
    let payload = STANDARD.encode("n,a=ada@example.org,\x01auth=Bearer tok.en\x01\x01");
    assert!(sent.contains(&format!("AUTHENTICATE \"OAUTHBEARER\" \"{payload}\"\r\n")), "{sent}");
    assert!(sent.ends_with("\"AQ==\"\r\n"), "{sent}");
}

#[test]
fn xoauth2_when_oauthbearer_isnt_offered() {
    let mut s = Script::new("\"SASL\" \"XOAUTH2\"\r\nOK\r\nOK (SASL \"ZG9uZQ==\") \"Logged in.\"\r\n");
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    sieve.authenticate_token("ada@example.org", "tok.en").unwrap();
    assert!(sieve.is_authenticated());
    let payload = xoauth2("ada@example.org", "tok.en").unwrap().to_string();
    assert!(s.sent().contains(&format!("AUTHENTICATE \"XOAUTH2\" \"{payload}\"")), "{}", s.sent());
}

#[test]
fn a_long_token_goes_as_a_literal() {
    let token = "t".repeat(2000);
    let mut s = Script::new("\"SASL\" \"XOAUTH2\"\r\nOK\r\nOK\r\n");
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    sieve.authenticate_xoauth2("ada@example.org", &token).unwrap();
    let payload = xoauth2("ada@example.org", &token).unwrap().to_string();
    assert!(s.sent().contains(&format!("AUTHENTICATE \"XOAUTH2\" {{{}+}}\r\n{payload}\r\n", payload.len())), "{}", s.sent());
}

#[test]
fn the_oauthbearer_header_escapes_the_user() {
    let decoded = |payload: zeroize::Zeroizing<String>| String::from_utf8(STANDARD.decode(payload.as_str()).unwrap()).unwrap();
    assert_eq!(decoded(oauthbearer("a,b=c@example.org", "t").unwrap()), "n,a=a=2Cb=3Dc@example.org,\x01auth=Bearer t\x01\x01");
    for (user, token) in [("ada\x01", "t"), ("ada", "t\r\n"), ("ada", "")] {
        assert!(matches!(oauthbearer(user, token), Err(ProtoError::Unsent(_))), "{user:?} {token:?}");
    }
}

#[test]
fn scripts_are_listed_with_the_active_one() {
    let s = session("\"vacation\"\r\n{9}\r\nmailcraft ACTIVE\r\n\"old \\\"rules\\\"\"\r\nOK \"Listscripts completed.\"\r\n", |sieve| {
        assert_eq!(
            sieve.list_scripts().unwrap(),
            vec![
                ScriptEntry { name: "vacation".into(), active: false },
                ScriptEntry { name: "mailcraft".into(), active: true },
                ScriptEntry { name: "old \"rules\"".into(), active: false },
            ]
        );
    });
    assert_eq!(s.sent(), "LISTSCRIPTS\r\n");
}

#[test]
fn a_script_is_read_whole_from_its_literal() {
    let script = "require \"vacation\";\r\nvacation \"Away\";\r\n";
    let server =
        format!("{{{}}}\r\n{script}\r\nOK \"Getscript completed.\"\r\nNO (NONEXISTENT) \"There is no script by that name\"\r\n", script.len());
    let s = session(&server, |sieve| {
        assert_eq!(sieve.get_script("mailcraft").unwrap().as_deref(), Some(script));
        assert_eq!(sieve.get_script("gone").unwrap(), None);
    });
    assert_eq!(s.sent(), "GETSCRIPT \"mailcraft\"\r\nGETSCRIPT \"gone\"\r\n");
}

#[test]
fn a_getscript_without_a_script_is_an_error() {
    session("OK\r\n\"a\"\r\n\"b\"\r\nOK\r\n", |sieve| {
        for _ in 0..2 {
            assert_eq!(sieve.get_script("x").unwrap_err(), ProtoError::Protocol(said!("the server didn't send the script")));
        }
    });
}

#[test]
fn putscript_sends_the_script_as_a_literal_byte_for_byte() {
    let script = "require [\"fileinto\"];\r\n# \"quoted\" \\ and\r\n.\r\nfileinto \"Lists\";\r\n";
    let s = session("OK\r\nOK (WARNINGS) \"line 2: unused\"\r\nNO \"line 1: unknown extension\"\r\n", |sieve| {
        assert_eq!(sieve.put_script("mailcraft", script).unwrap(), None);
        assert_eq!(sieve.put_script("mailcraft", script).unwrap().as_deref(), Some("line 2: unused"));
        assert_eq!(rejected(sieve.put_script("mailcraft", "junk")), "line 1: unknown extension");
    });
    let sent = s.sent();
    assert!(sent.starts_with(&format!("PUTSCRIPT \"mailcraft\" {{{}+}}\r\n{script}\r\n", script.len())), "{sent}");
}

#[test]
fn checkscript_setactive_deletescript_and_havespace() {
    let server =
        "OK\r\nOK\r\nOK\r\nOK\r\nNO (ACTIVE) \"You may not delete an active script\"\r\nOK\r\nNO (QUOTA/MAXSIZE) \"Too big\"\r\nNO \"Huh\"\r\n";
    let s = session(server, |sieve| {
        assert_eq!(sieve.check_script("keep;").unwrap(), ScriptCheck::Fine);
        sieve.set_active("mailcraft").unwrap();
        sieve.deactivate().unwrap();
        sieve.delete_script("old").unwrap();
        assert_eq!(rejected(sieve.delete_script("mailcraft")), "You may not delete an active script");
        assert!(sieve.have_space("mailcraft", 100).unwrap());
        assert!(!sieve.have_space("mailcraft", 10_000_000).unwrap());
        assert_eq!(rejected(sieve.have_space("mailcraft", 1)), "Huh");
    });
    assert_eq!(
        s.sent(),
        "CHECKSCRIPT {5+}\r\nkeep;\r\nSETACTIVE \"mailcraft\"\r\nSETACTIVE \"\"\r\nDELETESCRIPT \"old\"\r\nDELETESCRIPT \"mailcraft\"\r\nHAVESPACE \"mailcraft\" 100\r\nHAVESPACE \"mailcraft\" 10000000\r\nHAVESPACE \"mailcraft\" 1\r\n"
    );
}

#[test]
fn checkscript_brings_the_servers_words_whole_with_their_lines() {
    // Errors as a literal of several lines (as Dovecot sends them), warnings, a refusal with a code
    // and no words.
    let errors = "line 3: error: unknown command 'fileinto'.\r\n\r\n\r\nline 5: error: missing ';'.\r\n";
    let server = format!("NO {{{}}}\r\n{errors}\r\nOK (WARNINGS) \"line 2: warning: \x07odd\tthing\"\r\nNO (QUOTA/MAXSIZE)\r\n", errors.len());
    session(&server, |sieve| {
        assert_eq!(
            sieve.check_script("x;").unwrap(),
            ScriptCheck::Errors("line 3: error: unknown command 'fileinto'.\n\nline 5: error: missing ';'.".into())
        );
        assert_eq!(sieve.check_script("x;").unwrap(), ScriptCheck::Warnings("line 2: warning: odd thing".into()));
        assert_eq!(sieve.check_script("x;").unwrap(), ScriptCheck::Errors("QUOTA/MAXSIZE".into()));
    });
}

#[test]
fn the_kept_text_of_a_check_is_capped_on_a_character_boundary() {
    let long = "ä".repeat(MAX_CHECK_TEXT);
    let kept = kept_text(&long);
    assert!(kept.len() <= MAX_CHECK_TEXT && kept.ends_with('…'), "{}", kept.len());
    let lines = "error\r\n".repeat(MAX_CHECK_TEXT);
    let kept = kept_text(&lines);
    assert!(kept.len() <= MAX_CHECK_TEXT && kept.ends_with('…'));
    assert!(!kept.contains('\r'));
    // No control or direction character, a lone CR is a line break, blank ends go.
    assert_eq!(kept_text("\n\n a\u{202e}b\u{0}\rc\u{2028}\n\n"), " ab\nc");
    assert_eq!(kept_text(""), "");
}

#[test]
fn a_refusal_without_words_says_its_code_or_that_it_was_refused() {
    session("NO (TRYLATER)\r\nNO\r\n", |sieve| {
        assert_eq!(rejected(sieve.set_active("a")), "TRYLATER");
        assert_eq!(sieve.set_active("a").unwrap_err(), ProtoError::Rejected(said!("the command was refused")));
    });
}

#[test]
fn a_referral_is_never_followed() {
    for answer in ["BYE (REFERRAL \"sieve://elsewhere.example.org\") \"Try Remote.\"\r\n", "NO (REFERRAL \"sieve://elsewhere.example.org\")\r\n"] {
        session(answer, |sieve| {
            let err = sieve.list_scripts().unwrap_err();
            assert_eq!(err, referral(), "{answer:?}");
            assert!(!err.to_string().contains("elsewhere"));
        });
    }
    // At sign-in too.
    session("BYE (REFERRAL \"sieve://elsewhere.example.org\")\r\n", |sieve| {
        assert_eq!(sieve.authenticate_plain("ada", "pw").unwrap_err(), referral());
    });
}

#[test]
fn bye_in_the_middle_ends_the_session() {
    session("BYE \"Shutting down\"\r\n", |sieve| {
        let err = sieve.list_scripts().unwrap_err();
        assert!(matches!(&err, ProtoError::Io(why) if why.to_string().contains("Shutting down")), "{err:?}");
    });
}

#[test]
fn names_that_cant_be_sent_are_refused_before_anything_is() {
    let long = "n".repeat(MAX_NAME + 1);
    let s = session("", |sieve| {
        for name in ["", "a\r\nDELETESCRIPT \"x\"", "a\nb", "a\0b", "tab\there", "\u{2028}", "\u{85}", long.as_str()] {
            assert!(matches!(sieve.get_script(name), Err(ProtoError::Protocol(_))), "{name:?}");
            assert!(matches!(sieve.put_script(name, "keep;"), Err(ProtoError::Protocol(_))), "{name:?}");
            assert!(matches!(sieve.set_active(name), Err(ProtoError::Protocol(_))), "{name:?}");
            assert!(matches!(sieve.delete_script(name), Err(ProtoError::Protocol(_))), "{name:?}");
            assert!(matches!(sieve.have_space(name, 1), Err(ProtoError::Protocol(_))), "{name:?}");
        }
    });
    assert_eq!(s.sent(), "");
    // Quotes and backslashes are escaped, other letters go as they are.
    assert_eq!(string("a \"b\" \\c ä".as_bytes()), "\"a \\\"b\\\" \\\\c ä\"".as_bytes());
}

#[test]
fn a_script_too_large_to_send_is_refused() {
    let big = "#".repeat(MAX_SCRIPT + 1);
    let s = session("", |sieve| {
        assert!(matches!(sieve.put_script("mailcraft", &big), Err(ProtoError::Protocol(_))));
        assert!(matches!(sieve.check_script(&big), Err(ProtoError::Protocol(_))));
    });
    assert_eq!(s.sent(), "");
}

#[test]
fn logout_takes_any_goodbye() {
    for answer in ["OK \"Logout completed.\"\r\n", "BYE\r\n", ""] {
        let mut s = Script::new(format!("{GREETING}{answer}"));
        ManageSieve::connect(&mut s).unwrap().logout().unwrap();
        assert_eq!(s.sent(), "LOGOUT\r\n");
    }
}

#[test]
fn a_broken_stream_is_a_connection_problem() {
    assert!(matches!(ManageSieve::connect(Broken(std::io::ErrorKind::ConnectionReset)), Err(ProtoError::Io(_))));
}

#[test]
fn capabilities_can_be_asked_for_again() {
    let s = session("\"SIEVE\" \"fileinto vacation include\"\r\n\"SASL\" \"\"\r\nOK\r\n", |sieve| {
        let caps = sieve.refresh_capabilities().unwrap();
        assert!(caps.has_extension("include"));
        assert!(caps.sasl.is_empty());
    });
    assert_eq!(s.sent(), "CAPABILITY\r\n");
}

/// LOGOUT is answered `OK` (RFC 5804 §2.3): a refusal or an answer that isn't one is an error,
/// and so is a LOGOUT that couldn't be sent; `BYE` or a hang-up after it is a goodbye.
#[test]
fn a_refused_or_garbled_logout_is_an_error() {
    let mut s = Script::new(format!("{GREETING}NO \"Not now\"\r\n"));
    assert_eq!(rejected(ManageSieve::connect(&mut s).unwrap().logout()), "Not now");
    let mut s = Script::new(format!("{GREETING}WHAT\r\n"));
    assert!(matches!(ManageSieve::connect(&mut s).unwrap().logout(), Err(ProtoError::Protocol(_))));
    // A session an error before left broken sends nothing, LOGOUT included.
    let mut rows = "\"x\"\r\n".repeat(MAX_DATA_LINES + 1);
    rows.push_str("OK\r\n");
    let mut s = Script::whole(format!("{GREETING}{rows}"));
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    assert!(sieve.list_scripts().is_err());
    assert!(sieve.logout().is_err());
    assert_eq!(s.sent(), "LISTSCRIPTS\r\n");
}

/// Only QUOTA and its kinds say there is no room; another code that begins with the same letters
/// is a refusal like any other.
#[test]
fn havespace_takes_quota_and_its_kinds_only() {
    session("NO (QUOTA) \"Over\"\r\nNO (QUOTA/MAXSCRIPTS) \"Too many\"\r\nNO (QUOTAX) \"Something else\"\r\n", |sieve| {
        assert!(!sieve.have_space("a", 1).unwrap());
        assert!(!sieve.have_space("a", 1).unwrap());
        assert_eq!(rejected(sieve.have_space("a", 1)), "Something else");
    });
}

/// A response code not known here is passed over whole, lists nested in it and all (RFC 5804 §4):
/// a script the server stored is stored.
#[test]
fn an_unknown_response_code_with_nested_arguments_is_passed_over() {
    session("OK (EXAMPLE (DETAIL (MORE) 3) \"x\") \"Stored.\"\r\nOK (WARNINGS (LINE 2)) \"line 2: odd\"\r\n", |sieve| {
        assert_eq!(sieve.put_script("mailcraft", "keep;").unwrap(), None);
        assert_eq!(sieve.put_script("mailcraft", "keep;").unwrap().as_deref(), Some("line 2: odd"));
    });
}

/// ARABIC LETTER MARK turns the direction of text too: it goes, Arabic letters stay.
#[test]
fn the_arabic_letter_mark_is_taken_out_of_a_servers_words() {
    assert_eq!(kept_text("line\u{061c} 2: \u{0639}\u{0631}\u{0628}\u{064a}"), "line 2: \u{0639}\u{0631}\u{0628}\u{064a}");
}

/// RFC 5804 has at most one active script: a listing with two is refused whole, as which of them
/// runs isn't known.
#[test]
fn a_listing_with_two_active_scripts_is_refused() {
    session("\"a\" ACTIVE\r\n\"b\" ACTIVE\r\nOK\r\n", |sieve| {
        assert!(matches!(sieve.list_scripts(), Err(ProtoError::Protocol(_))));
    });
    session("\"a\"\r\n\"b\" ACTIVE\r\n\"c\"\r\nOK\r\n", |sieve| {
        assert_eq!(sieve.list_scripts().unwrap().iter().filter(|s| s.active).count(), 1);
    });
}

/// After an answer that wasn't read to its end, nothing more is sent: the rest of it would be
/// taken for the next command's answer (its `OK` for a SETACTIVE the server refused). After a
/// whole `NO`, or a command refused before it was sent, the session goes on.
#[test]
fn a_session_with_an_answer_left_unread_sends_nothing_more() {
    let mut rows = "\"x\"\r\n".repeat(MAX_DATA_LINES + 1);
    rows.push_str("OK\r\nNO \"refused\"\r\n");
    let mut s = Script::whole(format!("{GREETING}{rows}"));
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    assert!(sieve.list_scripts().is_err());
    let err = sieve.set_active("mailcraft").unwrap_err();
    assert!(matches!(&err, ProtoError::Protocol(why) if why.to_string().contains("wasn't read to its end")), "{err:?}");
    assert!(format!("{sieve:?}").contains("broken: true"));
    drop(sieve);
    assert_eq!(s.sent(), "LISTSCRIPTS\r\n");

    let s = session("NO \"Huh\"\r\nOK\r\n", |sieve| {
        assert!(sieve.set_active("bad\nname").is_err());
        assert_eq!(rejected(sieve.set_active("a")), "Huh");
        sieve.set_active("b").unwrap();
    });
    assert_eq!(s.sent(), "SETACTIVE \"a\"\r\nSETACTIVE \"b\"\r\n");
}

/// The server's own words (its IMPLEMENTATION, which a careless one could fill with what it was
/// sent) stay out of the session's debug output.
#[test]
fn the_servers_words_stay_out_of_the_sessions_debug_output() {
    let server = "\"IMPLEMENTATION\" \"Sieve for ada hunter2\"\r\n\"SASL\" \"PLAIN\"\r\n\"SIEVE\" \"fileinto\"\r\nOK\r\n";
    let sieve = ManageSieve::connect(Script::new(server)).unwrap();
    assert_eq!(sieve.capabilities().implementation, "Sieve for ada hunter2");
    let shown = format!("{sieve:?}");
    assert!(!shown.contains("hunter2") && !shown.contains("fileinto"), "{shown}");
    assert!(shown.contains("extensions: 1"), "{shown}");
}

/// A string whose escapes would take it past 1024 octets between the quotes goes as a literal.
#[test]
fn escapes_count_towards_the_quoted_limit() {
    let quotes = vec![b'"'; 513];
    assert!(string(&quotes).starts_with(b"{513+}\r\n"));
    let fits = vec![b'"'; 512];
    let sent = string(&fits);
    assert_eq!((sent.first(), sent.len()), (Some(&b'"'), 1024 + 2));
}

/// A cancelled sign-in is answered `NO` (RFC 5804 §2.1). One the server accepts all the same is an
/// error, and the session sends nothing more: the server may take it for signed in. After `NO` it
/// goes on.
#[test]
fn a_cancelled_sign_in_the_server_accepts_ends_the_session() {
    let mut s = Script::new(format!("{GREETING}\"cXVlc3Rpb24=\"\r\nOK\r\n"));
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    assert!(matches!(sieve.authenticate_plain("ada@example.org", "hunter2"), Err(ProtoError::Protocol(_))));
    let err = sieve.list_scripts().unwrap_err();
    assert!(matches!(&err, ProtoError::Protocol(why) if why.to_string().contains("wasn't read to its end")), "{err:?}");
    drop(sieve);
    assert!(!s.sent().contains("LISTSCRIPTS"), "{}", s.sent());

    let mut s = Script::new(format!("{GREETING}\"cXVlc3Rpb24=\"\r\nNO \"cancelled\"\r\n\"a\"\r\nOK\r\n"));
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    assert!(matches!(sieve.authenticate_plain("ada@example.org", "hunter2"), Err(ProtoError::Auth(_))));
    assert_eq!(sieve.list_scripts().unwrap().len(), 1);
}

/// `BYE` ends the session wherever it comes, at sign-in and in a capability listing too: nothing
/// more is sent on it.
#[test]
fn bye_at_sign_in_or_in_the_capabilities_sends_nothing_more() {
    let s = session("BYE \"Shutting down\"\r\n", |sieve| {
        assert!(matches!(sieve.authenticate_plain("ada@example.org", "hunter2"), Err(ProtoError::Io(_))));
        assert!(matches!(sieve.list_scripts(), Err(ProtoError::Protocol(_))));
    });
    assert!(!s.sent().contains("LISTSCRIPTS"), "{}", s.sent());
    let s = session("\"SIEVE\" \"fileinto\"\r\nBYE \"Shutting down\"\r\n", |sieve| {
        assert!(matches!(sieve.refresh_capabilities(), Err(ProtoError::Io(_))));
        assert!(matches!(sieve.list_scripts(), Err(ProtoError::Protocol(_))));
    });
    assert_eq!(s.sent(), "CAPABILITY\r\n");
}

/// The capabilities are bounded in bytes all told, not only in lines: many long ones end the
/// session (in a greeting and when asked for again); short ones are read as before.
#[test]
fn capabilities_too_long_all_told_are_refused() {
    let big = "x".repeat(512 * 1024);
    let rows = format!("\"X-BIG\" {{{n}}}\r\n{big}\r\n", n = big.len()).repeat(3);
    let s = session(&format!("{rows}OK\r\n"), |sieve| {
        let err = sieve.refresh_capabilities().unwrap_err();
        assert!(matches!(&err, ProtoError::Protocol(why) if why.to_string().contains("too long")), "{err:?}");
        assert!(matches!(sieve.list_scripts(), Err(ProtoError::Protocol(_))));
    });
    assert_eq!(s.sent(), "CAPABILITY\r\n");
    assert!(ManageSieve::connect(Script::whole(format!("{rows}OK\r\n"))).is_err());
    let one = format!("\"X-BIG\" {{{n}}}\r\n{big}\r\n\"SASL\" \"PLAIN\"\r\nOK\r\n", n = big.len());
    assert!(ManageSieve::connect(Script::whole(one)).unwrap().capabilities().offers("PLAIN"));
}

/// After a cancelled sign-in only an end is read: a server that sends data instead (RFC 5804
/// §2.1 has `NO`) ends the session at once, and nothing more is read or sent.
#[test]
fn data_after_a_cancelled_sign_in_ends_the_session() {
    let mut s = Script::new(format!("{GREETING}\"cXVlc3Rpb24=\"\r\n\"more\"\r\nNO \"cancelled\"\r\n"));
    let mut sieve = ManageSieve::connect(&mut s).unwrap();
    let err = sieve.authenticate_plain("ada@example.org", "hunter2").unwrap_err();
    assert!(matches!(&err, ProtoError::Protocol(_)), "{err:?}");
    assert!(sieve.is_broken());
    assert!(matches!(sieve.list_scripts(), Err(ProtoError::Protocol(_))));
    drop(sieve);
    assert!(!s.sent().contains("LISTSCRIPTS"), "{}", s.sent());
}

/// A stream that says what `script` has and then nothing, the connection still open: every read
/// after times out.
struct ThenSilent(Script);

impl Read for ThenSilent {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.0.finished() { Err(std::io::ErrorKind::TimedOut.into()) } else { self.0.read(buf) }
    }
}

impl Write for ThenSilent {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

/// LOGOUT that the server never answers while the connection stays open is no goodbye.
#[test]
fn a_logout_left_unanswered_is_an_error() {
    let sieve = ManageSieve::connect(ThenSilent(Script::new(GREETING))).unwrap();
    let err = sieve.logout().unwrap_err();
    assert!(matches!(&err, ProtoError::Io(why) if why.to_string().contains("too long")), "{err:?}");
}

/// What the server says it can do is its own words, which could repeat what it was sent: only how
/// many there are reaches debug output.
#[test]
fn the_servers_capability_words_stay_out_of_debug_output() {
    let caps = Capabilities {
        implementation: "hunter2 Sieve".into(),
        sasl: vec!["PLAIN".into()],
        extensions: vec!["hunter2".into()],
        version: Some("hunter2".into()),
        ..Capabilities::default()
    };
    let shown = format!("{caps:?}");
    assert!(!shown.contains("hunter2") && !shown.contains("PLAIN"), "{shown}");
    assert!(shown.contains("extensions: 1"), "{shown}");
    assert_eq!(caps.implementation, "hunter2 Sieve");
}

/// A `)` with no `(` before it, or a `(` never closed, after the response code is no answer:
/// a write the server answered that way isn't taken for done, and nothing more is sent. Brackets
/// that pair up in a careless server's words still pass (#2106).
#[test]
fn an_unmatched_bracket_after_the_code_is_no_answer() {
    for answer in ["OK (WARNINGS))\r\n", "OK (WARNINGS) \"done\" )\r\n", "OK done (soon\r\n", "OK ) done\r\n"] {
        session(answer, |sieve| {
            assert!(matches!(sieve.put_script("mailcraft", "keep;"), Err(ProtoError::Protocol(_))), "{answer:?}");
            assert!(sieve.is_broken(), "{answer:?}");
        });
    }
    session("OK Script (mailcraft) stored\r\n", |sieve| {
        assert_eq!(sieve.put_script("mailcraft", "keep;").unwrap(), None);
    });
}
