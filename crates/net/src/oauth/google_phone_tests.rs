// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Google's sign-in as a phone does it: through the app's own scheme, with a client that has no
//! secret. A fake token endpoint and a hand-back that plays the system; the address that comes
//! back is hostile. Nothing leaves this machine, and every name is invented.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::*;
use crate::fake::{FakeHttp, json_answer};

const SCHEME: &str = "org.example.mail";
const CLIENT: &str = "0000-placeholder.apps.googleusercontent.com";
const MAIL: &str = "https://mail.google.com/ openid email";

fn phone() -> OAuth {
    OAuth { provider: OAuthProvider::Google, client_id: CLIENT.into(), ..Default::default() }
}

fn ends(server: &FakeHttp) -> Endpoints {
    Endpoints { authorize: server.url("/authorize"), token: server.url("/token"), ..Endpoints::of(&phone()) }
}

fn answer(email: Option<&str>, scope: Option<&str>, aud: &str) -> Vec<u8> {
    let now = mailcraft_time::now();
    let mut claims = serde_json::json!({"iss": "https://accounts.google.com", "aud": aud, "azp": aud, "iat": now - 60, "exp": now + 3_540});
    if let Some(email) = email {
        claims["email"] = email.into();
    }
    let mut body = serde_json::json!({
        "token_type": "Bearer", "expires_in": 3599, "access_token": "fake-access", "refresh_token": "fake-refresh",
        "id_token": format!("e30.{}.sig", URL_SAFE_NO_PAD.encode(claims.to_string().as_bytes())),
    });
    if let Some(scope) = scope {
        body["scope"] = scope.into();
    }
    json_answer("200 OK", &body.to_string())
}

fn good() -> Vec<u8> {
    answer(Some("ada@example.org"), Some(MAIL), CLIENT)
}

fn fields(query: &str) -> HashMap<String, String> {
    http::pairs(query).into_iter().collect()
}

fn form(server: &FakeHttp, n: usize) -> HashMap<String, String> {
    fields(server.request(n).split_once("\r\n\r\n").unwrap().1)
}

/// A sign-in whose page comes back to `template` (`{state}` filled in): how it ended, and the page.
fn back(server: &FakeHttp, oauth: &OAuth, template: &str) -> (Result<Tokens, Ending>, String) {
    let seen = Arc::new(Mutex::new(String::new()));
    let (page, template) = (seen.clone(), template.to_string());
    let handback = move |_: &AtomicBool, _: Duration| {
        let url = page.lock().unwrap().clone();
        let state = fields(url.split_once('?').map_or("", |(_, q)| q)).get("state").cloned().unwrap_or_default();
        Ok(template.replace("{state}", &state))
    };
    let via = RedirectStrategy::CustomScheme(CustomScheme::new(SCHEME, DEFAULT_REDIRECT_PATH, &handback).unwrap());
    let noted = seen.clone();
    let open = move |url: &str| *noted.lock().unwrap() = url.to_string();
    let end = sign_in_google_phone_via(&ends(server), oauth, "ada@example.org", &open, &AtomicBool::new(false), &via);
    let url = seen.lock().unwrap().clone();
    (end, url)
}

/// As Google sends it back, with what it adds.
fn real() -> String {
    format!(
        "{SCHEME}:/oauth2redirect?state={{state}}&iss=https://accounts.google.com&code=4/the-code&scope=email%20https://mail.google.com/%20openid&authuser=0&hd=example.org&prompt=consent"
    )
}

#[test]
fn a_phone_signs_in_through_its_scheme_with_pkce_and_no_secret() {
    let server = FakeHttp::answering(good());
    let (end, page) = back(&server, &phone(), &real());
    let tokens = end.unwrap();
    assert_eq!((tokens.access.as_str(), tokens.refresh.as_str(), tokens.email.as_str()), ("fake-access", "fake-refresh", "ada@example.org"));
    let asked = fields(page.split_once('?').unwrap().1);
    let uri = format!("{SCHEME}:/oauth2redirect");
    assert_eq!((asked["redirect_uri"].as_str(), asked["client_id"].as_str()), (uri.as_str(), CLIENT));
    assert_eq!((asked["scope"].as_str(), asked["access_type"].as_str()), (MAIL, "offline"));
    assert_eq!((asked["code_challenge_method"].as_str(), asked["login_hint"].as_str()), ("S256", "ada@example.org"));
    assert!(asked["state"].len() >= 32);
    let sent = form(&server, 0);
    assert_eq!((sent["code"].as_str(), sent["redirect_uri"].as_str(), sent["client_id"].as_str()), ("4/the-code", uri.as_str(), CLIENT));
    assert_eq!(challenge(&sent["code_verifier"]), asked["code_challenge"]);
    assert!(!sent.contains_key("client_secret"), "a phone's client has no secret to send");
    // Whoever catches the redirect has the code alone: the verifier was never on the page.
    assert!(!page.contains(&sent["code_verifier"]));
}

#[test]
fn a_foreign_old_or_repeated_redirect_is_refused_and_nothing_is_traded() {
    for hostile in [
        format!("{SCHEME}:/oauth2redirect?code=c&state=an-earlier-sign-ins-state"),
        format!("{SCHEME}:/oauth2redirect?code=c"),
        format!("{SCHEME}:/oauth2redirect?code=c&state={{state}}&code=d"),
        format!("{SCHEME}:/oauth2redirect?code=c&state={{state}}&state=x"),
        format!("{SCHEME}:/oauth2redirect?code=c&state={{state}}&iss=https://login.example.org"),
        format!("{SCHEME}:/oauth2redirect?code=c&state={{state}}&iss="),
        format!("{SCHEME}:/oauth2redirect?state={{state}}"),
        format!("{SCHEME}:/oauth2redirect?code=c&state={{state}}#more"),
        format!("{SCHEME}://oauth2redirect?code=c&state={{state}}"),
        format!("{SCHEME}:/oauth2redirect/x?code=c&state={{state}}"),
        "org.example.other:/oauth2redirect?code=c&state={state}".to_string(),
        "http://127.0.0.1/?code=c&state={state}".to_string(),
        format!("{SCHEME}:/oauth2redirect?code=c&state={{state}}&x={}", "y".repeat(9_000)),
        String::new(),
    ] {
        let server = FakeHttp::answering(good());
        let (end, _) = back(&server, &phone(), &hostile);
        assert!(matches!(end, Err(Ending::Other(_))), "{hostile}: {end:?}");
        assert_eq!(server.asked(), 0, "{hostile}");
        // What is said of it repeats nothing of it.
        let said = format!("{end:?}");
        assert!(!said.contains("oauth2redirect") && !said.contains("login.example.org"), "{said}");
    }
}

/// RFC 6749 §4.1.2: what isn't known is ignored, once the state says whose answer it is.
#[test]
fn a_field_google_adds_tomorrow_does_not_end_the_sign_in() {
    let server = FakeHttp::answering(good());
    let (end, _) = back(&server, &phone(), &format!("{}&something_new=1", real()));
    assert!(end.is_ok(), "{end:?}");
}

#[test]
fn the_owners_no_on_the_page_is_a_no() {
    let server = FakeHttp::answering(good());
    let (end, _) = back(&server, &phone(), &format!("{SCHEME}:/oauth2redirect?error=access_denied&state={{state}}"));
    assert_eq!(end, Err(Ending::Declined));
    assert_eq!(server.asked(), 0);
}

#[test]
fn a_sign_in_without_mail_access_is_told_apart_and_brings_nothing() {
    let server = FakeHttp::answering(answer(Some("ada@example.org"), Some("openid https://www.googleapis.com/auth/userinfo.email"), CLIENT));
    let (end, _) = back(&server, &phone(), &real());
    assert_eq!(end, Err(Ending::MailNotAllowed));
    // An answer that leaves the scope out gave what was asked (RFC 6749 §5.1).
    let server = FakeHttp::answering(answer(Some("ada@example.org"), None, CLIENT));
    assert!(back(&server, &phone(), &real()).0.is_ok());
    // A scope Google refuses gave nothing, on the page or at the token address.
    let refused = FakeHttp::answering(json_answer("400 Bad Request", r#"{"error":"invalid_scope"}"#));
    for template in [real(), format!("{SCHEME}:/oauth2redirect?error=invalid_scope&state={{state}}")] {
        let (end, _) = back(&refused, &phone(), &template);
        assert!(matches!(end, Err(Ending::Other(_))), "{template}: {end:?}");
    }
}

#[test]
fn a_sign_in_that_names_nobody_or_is_for_another_program_is_refused() {
    for body in [answer(None, Some(MAIL), CLIENT), answer(Some("ada@example.org"), Some(MAIL), "someone-else.apps.googleusercontent.com")] {
        let server = FakeHttp::answering(body);
        let (end, _) = back(&server, &phone(), &real());
        assert!(matches!(end, Err(Ending::Unusable(_))), "{end:?}");
        assert!(!format!("{end:?}").contains("fake-"));
    }
}

#[test]
fn a_build_with_no_client_opens_no_page_and_a_port_is_no_way_back() {
    let server = FakeHttp::answering(good());
    for id in ["", " ", "two words", &"x".repeat(300)] {
        let (end, page) = back(&server, &OAuth { client_id: id.into(), ..phone() }, &real());
        assert!(matches!(end, Err(Ending::Other(NetError::Config(_)))), "{id}: {end:?}");
        assert!(page.is_empty(), "{id}");
    }
    let end = sign_in_google_phone_via(&ends(&server), &phone(), "", &|_| {}, &AtomicBool::new(false), &RedirectStrategy::Loopback);
    assert!(matches!(end, Err(Ending::Other(NetError::Config(_)))), "{end:?}");
    assert!(matches!(refresh_google_phone_at(&ends(&server), &OAuth { client_id: String::new(), ..phone() }, "r"), Err(NetError::Config(_))));
    assert_eq!(server.asked(), 0);
}

#[test]
fn a_renewal_sends_no_secret_and_a_revoked_grant_is_a_sign_in_that_is_over() {
    let server = FakeHttp::answering(json_answer("200 OK", r#"{"token_type":"Bearer","expires_in":3599,"access_token":"next"}"#));
    let tokens = refresh_google_phone_at(&ends(&server), &phone(), "kept-refresh").unwrap();
    assert_eq!((tokens.access.as_str(), tokens.refresh.as_str()), ("next", "kept-refresh"));
    let sent = form(&server, 0);
    assert_eq!((sent["grant_type"].as_str(), sent["refresh_token"].as_str(), sent["client_id"].as_str()), ("refresh_token", "kept-refresh", CLIENT));
    assert!(!sent.contains_key("client_secret"));

    let gone = FakeHttp::answering(json_answer("400 Bad Request", r#"{"error":"invalid_grant","error_description":"kept-refresh was revoked"}"#));
    let over = refresh_google_phone_at(&ends(&gone), &phone(), "kept-refresh").unwrap_err();
    assert!(over.is_refused_sign_in() && !format!("{over:?} {over}").contains("kept-refresh"), "{over:?}");
    // Nor is a no to this program: the owner's sign-in may be good yet, and is kept.
    let client =
        FakeHttp::answering(json_answer("401 Unauthorized", r#"{"error":"invalid_client","error_description":"The OAuth client was not found."}"#));
    assert!(!refresh_google_phone_at(&ends(&client), &phone(), "kept-refresh").unwrap_err().is_refused_sign_in());
    // A server's bad moment is not the end of a sign-in.
    let busy = FakeHttp::answering(json_answer("503 Service Unavailable", "{}"));
    assert!(!refresh_google_phone_at(&ends(&busy), &phone(), "kept-refresh").unwrap_err().is_refused_sign_in());
}
