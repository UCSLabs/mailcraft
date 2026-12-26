// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Google Calendar's run: the token goes to Google's CalDAV service and nowhere else, a password
//! never does, and the calendars Google keeps outside the home are read.

use std::cell::RefCell;

use mailcraft_dav::http::{HttpExchange, HttpRequest, HttpResponse, TransportError};
use mailcraft_dav::standin::{Quirks, StandIn};
use mailcraft_model::dav_google::{GOOGLE_CALDAV_ORIGIN, GOOGLE_CALDAV_ROOT};
use mailcraft_model::{DavAsk, DavProblem};

use super::*;

const TOKEN: &str = "test-only-access-token";
const NOW: i64 = 1_791_993_600;
const HOME: &str = "https://apidata.googleusercontent.com/caldav/v2/owner%40example.org/";

fn event(uid: &str) -> String {
    format!(
        "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART:20261201T100000Z\r\nSUMMARY:{uid}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n"
    )
}

/// A stand-in at Google's origin, laid out as Google is, taking the token alone.
fn google() -> StandIn {
    let s = StandIn::new(GOOGLE_CALDAV_ORIGIN, "owner@example.org", "never-used").unwrap().with_bearer(TOKEN);
    s.set_quirks(Quirks { google: true, ..Quirks::default() });
    s.add_calendar("owner%40example.org", "owner@example.org", false);
    s.add_calendar("c_dekra%40group.calendar.google.com", "Dekra", false);
    s.add_calendar("holidays%40virtual", "Holidays", true);
    s
}

fn ask() -> DavAsk {
    DavAsk { account: 3, email: "owner@example.org".into(), homes: vec![HOME.into()], list_homes: true, google: true, ..Default::default() }
}

/// A password lookup that fails the test if it is ever asked.
fn never(origin: &str) -> Option<String> {
    panic!("a password was asked for {origin}");
}

#[test]
fn the_stand_in_is_where_google_keeps_its_calendars() {
    let s = google();
    assert!(s.collection_url("c_dekra%40group.calendar.google.com").starts_with(GOOGLE_CALDAV_ROOT));
    assert!(!s.collection_url("c_dekra%40group.calendar.google.com").starts_with(HOME));
}

#[test]
fn every_calendar_of_the_home_is_read_with_the_token_from_the_first_request() {
    let s = google();
    s.put_directly("c_dekra%40group.calendar.google.com", "a1.ics", &event("a1")).unwrap();
    s.put_directly("owner%40example.org", "b1.ics", &event("b1")).unwrap();
    let out = run_signed(&ask(), Sign::Token(TOKEN), &s, NOW, &Limits::default());
    assert!(s.violations().is_empty(), "{:?}", s.violations());
    assert_eq!(out.problem, DavProblem::None);
    let listing = out.listing.as_ref().unwrap();
    let mut names: Vec<(&str, bool)> = listing.calendars.iter().map(|c| (c.name.as_str(), c.read_only)).collect();
    names.sort();
    assert_eq!(names, vec![("Dekra", false), ("Holidays", true), ("owner@example.org", false)]);
    assert!(listing.complete);
    let dekra = out.collections.iter().find(|c| c.href == s.collection_url("c_dekra%40group.calendar.google.com")).unwrap();
    assert_eq!(dekra.changes.len(), 1);
    assert!(dekra.complete);
    // Every request carried the token, and the first one already did: no challenge is waited for.
    let seen = s.seen();
    assert!(!seen.is_empty() && seen.iter().all(|r| r.authorized), "{seen:?}");
}

#[test]
fn a_refused_token_asks_for_a_sign_in_never_a_password() {
    let s = google();
    let out = run_signed(&ask(), Sign::Token("another-token"), &s, NOW, &Limits::default());
    assert_eq!(out.problem, DavProblem::SignInAgain);
    assert_eq!(s.seen().len(), 1, "no second try");
}

#[test]
fn a_token_that_could_carry_anything_else_is_never_sent() {
    let s = google();
    for bad in ["", "a b", "a\r\nX-Injected: 1"] {
        let out = run_signed(&ask(), Sign::Token(bad), &s, NOW, &Limits::default());
        assert_eq!(out.problem, DavProblem::SignInAgain);
    }
    assert!(s.seen().is_empty());
}

/// A server that answers with what the test says, noting where each request went and whether it
/// carried a credential.
struct Scripted {
    answer: Box<dyn Fn(&HttpRequest) -> HttpResponse>,
    seen: RefCell<Vec<(String, Option<String>)>>,
}

impl HttpExchange for Scripted {
    fn exchange(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        self.seen.borrow_mut().push((request.url().to_string(), request.field("authorization").map(str::to_string)));
        Ok((self.answer)(request))
    }
}

fn multistatus(body: &str) -> HttpResponse {
    HttpResponse::new(
        207,
        format!("<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\" xmlns:c=\"urn:ietf:params:xml:ns:caldav\">{body}</d:multistatus>")
            .into_bytes(),
    )
}

fn calendar(href: &str) -> String {
    format!(
        "<d:response><d:href>{href}</d:href><d:propstat><d:prop><d:resourcetype><d:collection/><c:calendar/></d:resourcetype><d:displayname>X</d:displayname></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
    )
}

/// The home itself, as a listing names it first: a plain collection.
fn home() -> String {
    format!(
        "<d:response><d:href>{HOME}</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
    )
}

#[test]
fn the_token_goes_nowhere_but_googles_caldav_service() {
    // A listing that names calendars elsewhere: on another host, on another of Google's hosts,
    // and off the CalDAV service on Google's own origin.
    let x = Scripted {
        answer: Box::new(|_| {
            multistatus(&format!(
                "{}{}{}{}",
                home(),
                calendar("https://dav.example.org/cal/x/"),
                calendar("https://www.googleapis.com/caldav/v2/x/events/"),
                calendar("https://apidata.googleusercontent.com/other/x/"),
            ))
        }),
        seen: RefCell::new(Vec::new()),
    };
    let out = run_signed(&ask(), Sign::Token(TOKEN), &x, NOW, &Limits::default());
    let listing = out.listing.as_ref().unwrap();
    assert!(listing.calendars.is_empty(), "none of them is read: {:?}", listing.calendars.iter().map(|c| c.href.clone()).collect::<Vec<_>>());
    assert!(!listing.complete, "and what was left out is said");
    for (url, credential) in x.seen.borrow().iter() {
        assert!(url.starts_with(GOOGLE_CALDAV_ROOT), "{url}");
        assert_eq!(credential.as_deref(), Some(format!("Bearer {TOKEN}").as_str()));
    }
}

#[test]
fn a_redirect_off_googles_service_ends_the_run_with_the_token_unsent() {
    let x = Scripted {
        answer: Box::new(|_| HttpResponse::new(301, Vec::new()).with_field("Location", "https://dav.example.org/cal/")),
        seen: RefCell::new(Vec::new()),
    };
    let out = run_signed(&ask(), Sign::Token(TOKEN), &x, NOW, &Limits::default());
    assert_eq!(out.problem, DavProblem::Redirected);
    assert_eq!(x.seen.borrow().len(), 1);
}

#[test]
fn homes_that_are_not_googles_are_never_asked_under_googles_rules() {
    let x = Scripted { answer: Box::new(|_| multistatus("")), seen: RefCell::new(Vec::new()) };
    let mut ask = ask();
    ask.homes = vec!["https://dav.example.org/cal/".into(), "https://www.google.com/calendar/dav/x/".into()];
    let out = run_signed(&ask, Sign::Token(TOKEN), &x, NOW, &Limits::default());
    assert_eq!(out.problem, DavProblem::NotCalendarServer);
    assert!(x.seen.borrow().is_empty());
}

#[test]
fn a_token_never_goes_to_a_server_that_isnt_googles_nor_a_password_to_googles() {
    let x = Scripted { answer: Box::new(|_| multistatus("")), seen: RefCell::new(Vec::new()) };
    // A token for an ask that isn't Google Calendar's: refused before anything is sent.
    let plain = DavAsk { homes: vec!["https://dav.example.org/cal/".into()], google: false, ..ask() };
    let out = run_signed(&plain, Sign::Token(TOKEN), &x, NOW, &Limits::default());
    assert_eq!(out.problem, DavProblem::UnsupportedSignIn);
    // Passwords for Google Calendar's: refused before anything is sent, and never asked for.
    let out = run_signed(&ask(), Sign::Passwords(&never), &x, NOW, &Limits::default());
    assert_eq!(out.problem, DavProblem::SignInAgain);
    // And a run under the password rules never goes to Google's hosts at all.
    let typed = DavAsk { google: false, ..ask() };
    let out = run(&typed, &never, &x, NOW, &Limits::default());
    assert_eq!(out.problem, DavProblem::NotCalendarServer);
    assert!(x.seen.borrow().is_empty());
}

#[test]
fn a_home_google_refuses_with_a_403_asks_for_a_sign_in() {
    // (Google's answer to a token that doesn't allow the calendar, or one it no longer takes.)
    let x = Scripted { answer: Box::new(|_| HttpResponse::new(403, Vec::new())), seen: RefCell::new(Vec::new()) };
    let out = run_signed(&ask(), Sign::Token(TOKEN), &x, NOW, &Limits::default());
    assert_eq!(out.problem, DavProblem::SignInAgain, "not a server that has trouble: the owner can do something about it");
}

#[test]
fn the_stand_ins_endpoint_signs_in_with_its_token_once_it_takes_one() {
    let s = google();
    assert_eq!(s.credential().expose(), format!("Bearer {TOKEN}"));
    let plain = StandIn::new(GOOGLE_CALDAV_ORIGIN, "owner@example.org", "pw").unwrap();
    assert!(plain.credential().expose().starts_with("Basic "));
}

#[test]
fn turn_on_asks_google_for_the_calendar_and_who_signs_in_and_nothing_more() {
    let alone = crate::oauth::google_calendar_alone_scope();
    let asked: Vec<&str> = alone.split_ascii_whitespace().collect();
    assert_eq!(asked, ["openid", "email", mailcraft_model::dav_google::GOOGLE_CALENDAR_SCOPE]);
    // (The mail sign-in asks for the calendar beside the mail only when the host says so.)
    assert!(!crate::oauth::google_scope_with(false).contains(mailcraft_model::dav_google::GOOGLE_CALENDAR_SCOPE));
    assert!(crate::oauth::google_scope_with(true).contains(mailcraft_model::dav_google::GOOGLE_CALENDAR_SCOPE));
}
