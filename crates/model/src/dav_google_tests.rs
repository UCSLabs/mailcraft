// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
use super::*;
use crate::{Account, AccountKind, DavServer, OAuth, OAuthProvider};

fn google_account(email: &str) -> Account {
    Account {
        id: 4,
        email: email.into(),
        kind: AccountKind::Imap,
        oauth: Some(OAuth { provider: OAuthProvider::Google, ..Default::default() }),
        dav: DavServer::google_for(email),
        ..Default::default()
    }
}

#[test]
fn the_home_is_made_from_the_address_and_nothing_else() {
    assert_eq!(google_calendar_home("Ada@Example.org").as_deref(), Some("https://apidata.googleusercontent.com/caldav/v2/ada%40example.org/"));
    for bad in [
        "",
        "ada",
        "@example.org",
        "ada@",
        "ada@example",
        "a/b@example.org",
        "ada@exa?mple.org",
        "ada@example.org/../x",
        "ada b@example.org",
        "ada@@example.org",
    ] {
        assert_eq!(google_calendar_home(bad), None, "{bad}");
    }
    assert_eq!(google_calendar_home(&format!("{}@example.org", "a".repeat(260))), None);
}

#[test]
fn only_addresses_of_googles_caldav_service_are_googles() {
    for good in [
        "https://apidata.googleusercontent.com/caldav/v2/ada%40example.org/",
        "https://apidata.googleusercontent.com/caldav/v2/c_abc%40group.calendar.google.com/events/",
        "https://apidata.googleusercontent.com/caldav/v2/ada%40example.org/events/x1.ics",
        "HTTPS://APIDATA.googleusercontent.com/caldav/v2/ada%40example.org/",
    ] {
        assert!(is_google_caldav(good), "{good}");
    }
    for bad in [
        "http://apidata.googleusercontent.com/caldav/v2/ada%40example.org/",
        "https://apidata.googleusercontent.com:8443/caldav/v2/ada%40example.org/",
        "https://apidata.googleusercontent.com.example.org/caldav/v2/x/",
        "https://evil@apidata.googleusercontent.com/caldav/v2/x/",
        "https://www.googleapis.com/caldav/v2/x/",
        "https://apidata.googleusercontent.com/calendar/dav/x/",
        "https://apidata.googleusercontent.com/caldav/v2/../v3/x/",
        "https://apidata.googleusercontent.com/caldav/v2/x/%2e%2e/y",
        "https://apidata.googleusercontent.com/caldav/v2/x/?a=b",
        "https://apidata.googleusercontent.com/caldav/v2/x/#a",
        "https://apidata.googleusercontent.com/caldav/v2/x y/",
        "https://dav.example.org/caldav/v2/x/",
        "",
    ] {
        assert!(!is_google_caldav(bad), "{bad}");
    }
}

#[test]
fn googles_origin_is_named_only_under_googles_rules() {
    let home = "https://apidata.googleusercontent.com/caldav/v2/ada%40example.org/";
    assert_eq!(dav_origin(true, home).as_deref(), Some(GOOGLE_CALDAV_ORIGIN));
    // (Under the password rules Google's hosts have no origin: no password is held for them.)
    assert_eq!(dav_origin(false, home), None);
    assert_eq!(crate::origin_of(home), None);
    assert_eq!(dav_origin(true, "https://dav.example.org/cal/"), None);
    assert_eq!(dav_origin(false, "https://dav.example.org/cal/").as_deref(), Some("https://dav.example.org"));
}

#[test]
fn a_granted_scope_says_whether_the_calendars_are_allowed() {
    assert!(calendar_granted(""));
    assert!(calendar_granted("openid https://mail.google.com/ https://www.googleapis.com/auth/calendar email"));
    assert!(!calendar_granted("openid https://mail.google.com/ email"));
    assert!(!calendar_granted("https://www.googleapis.com/auth/calendar.readonly"));
}

#[test]
fn google_settings_hold_one_home_and_no_password_origin() {
    let server = DavServer::google_for("ada@example.org").unwrap();
    assert!(server.google && server.separate_password);
    assert_eq!(server.problem(), None);
    assert_eq!(server.reads_from(), vec![GOOGLE_CALDAV_ORIGIN.to_string()]);
    // No origin a password could be held for, asked for or sent to.
    assert!(server.origins().is_empty());
    assert!(server.home_origins().is_empty());
    assert!(server.accepts("https://apidata.googleusercontent.com/caldav/v2/c_1%40group.calendar.google.com/events/").is_ok());
    assert!(server.accepts("https://dav.example.org/cal/").is_err());
    // The same address under the password rules is refused.
    let typed = DavServer { calendar_homes: server.calendar_homes.clone(), ..Default::default() };
    assert!(typed.problem().is_some());
    assert!(typed.accepts(&server.calendar_homes[0]).is_err());
}

#[test]
fn google_settings_that_say_more_are_put_right_or_refused() {
    let mut server = DavServer::google_for("ada@example.org").unwrap();
    server.calendar_homes.push("https://dav.example.org/cal/".into());
    server.contact_homes.push("https://dav.example.org/card/".into());
    server.trusted = "ab".repeat(32);
    server.username = "someone".into();
    server.collections.push(crate::DavCollectionState { href: "https://dav.example.org/cal/x/".into(), ..Default::default() });
    server.collections.push(crate::DavCollectionState {
        href: "https://apidata.googleusercontent.com/caldav/v2/c_1%40group.calendar.google.com/events/".into(),
        ..Default::default()
    });
    assert!(server.problem().is_some());
    assert!(server.repair());
    assert_eq!(server.calendar_homes, vec!["https://apidata.googleusercontent.com/caldav/v2/ada%40example.org/".to_string()]);
    assert!(server.contact_homes.is_empty() && server.trusted.is_empty() && server.username.is_empty());
    assert_eq!(server.collections.len(), 1);
    assert_eq!(server.problem(), None);
}

#[test]
fn a_switch_to_or_from_google_is_another_server() {
    let google = DavServer::google_for("ada@example.org").unwrap();
    let plain = DavServer { google: false, ..google.clone() };
    assert!(google.is_another_server(&plain));
    assert_ne!(google.identity("ada@example.org"), plain.identity("ada@example.org"));
}

#[test]
fn only_an_account_that_signs_in_with_google_reads_google_calendar() {
    let account = google_account("ada@example.org");
    assert!(account.google_calendar());
    // Google's settings on an account with a password, or Microsoft's sign-in: never used.
    let password = Account { oauth: None, ..account.clone() };
    assert!(!password.google_calendar());
    let microsoft = Account { oauth: Some(OAuth { provider: OAuthProvider::Microsoft, ..Default::default() }), ..account.clone() };
    assert!(!microsoft.google_calendar());
    let exchange = Account { kind: AccountKind::Exchange, ..account.clone() };
    assert!(!exchange.google_calendar());
    let off = Account { dav: None, ..account.clone() };
    assert!(!off.google_calendar());
    // And its mail secret still never goes to a calendar server as a password.
    assert!(account.mail_secret_never_to_dav());
    assert!(!account.dav_may_use_mail_password(GOOGLE_CALDAV_ORIGIN));
}

#[test]
fn google_settings_come_back_from_a_file_as_they_went() {
    let server = DavServer::google_for("ada@example.org").unwrap();
    let text = serde_json::to_string(&server).unwrap();
    assert!(text.contains("\"google\":true"));
    let back: DavServer = serde_json::from_str(&text).unwrap();
    assert_eq!(back, server);
    // An older file has no such field: not Google's.
    let old: DavServer = serde_json::from_str(r#"{"calendarHomes":["https://dav.example.org/cal/"]}"#).unwrap();
    assert!(!old.google);
}
