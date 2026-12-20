// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Yahoo sign-in (#1101), against a stand-in token endpoint and a stand-in browser on this
//! computer, and the fake IMAP and SMTP servers. Every address, client and token here is made up;
//! no Yahoo account is contacted.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use mailcraft_model::oauth::{YAHOO_AUTHORIZE, YAHOO_ISSUER, YAHOO_REVOKE, YAHOO_SCOPE, YAHOO_TOKEN};
use proptest::prelude::*;
use serde_json::json;

use super::*;
use crate::fake::{FakeHttp, json_answer};

const CLIENT: &str = "dj0yJmk9c3RhbmQtaW4tY2xpZW50";
const PATIENCE: Duration = Duration::from_secs(10);

fn yahoo() -> OAuth {
    OAuth { provider: OAuthProvider::Yahoo, client_id: CLIENT.into(), ..Default::default() }
}

fn at(server: &FakeHttp) -> Endpoints {
    Endpoints { authorize: server.url("/oauth2/request_auth"), token: server.url("/oauth2/get_token"), ..Endpoints::of(&yahoo()) }
}

fn id_token(claims: &Value) -> String {
    format!("{}.{}.sig", URL_SAFE_NO_PAD.encode(r#"{"alg":"ES256"}"#), URL_SAFE_NO_PAD.encode(claims.to_string()))
}

fn claims(address: &str) -> Value {
    let now = mailcraft_time::now();
    json!({"iss": YAHOO_ISSUER, "aud": CLIENT, "sub": "stand-in", "iat": now - 60, "exp": now + 3_540, "email": address})
}

fn answer(id: Option<&Value>) -> Vec<u8> {
    let mut body = json!({"access_token": "fake-access", "refresh_token": "fake-refresh", "expires_in": 3600, "token_type": "bearer"});
    if let Some(claims) = id {
        body["id_token"] = json!(id_token(claims));
    }
    json_answer("200 OK", &body.to_string())
}

fn form(server: &FakeHttp, n: usize) -> HashMap<String, String> {
    http::pairs(server.request(n).split_once("\r\n\r\n").unwrap().1).into_iter().collect()
}

type Seen = Arc<Mutex<String>>;

/// A browser that comes back to the loopback redirect with a code and the page's own state, on a
/// thread of its own; the page it was given to open is kept in `seen`.
fn browser(seen: Seen) -> impl Fn(&str) {
    move |url: &str| {
        *seen.lock().unwrap() = url.into();
        let args: HashMap<String, String> = http::pairs(url.split_once('?').unwrap().1).into_iter().collect();
        let port: u16 = args["redirect_uri"].strip_prefix("http://127.0.0.1:").unwrap().trim_end_matches('/').parse().unwrap();
        let state = args["state"].clone();
        std::thread::spawn(move || {
            let mut socket = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
            socket.set_read_timeout(Some(PATIENCE)).unwrap();
            let request = format!("GET /?code=synthetic-code&state={state} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
            socket.write_all(request.as_bytes()).unwrap();
            let _ = socket.read_to_end(&mut Vec::new());
        });
    }
}

/// A stand-in token endpoint whose identity token carries back the nonce of the page in `seen`,
/// with the claims in `change` set (or, null, taken out); none at all without `identify`.
fn token_server(seen: Seen, change: Value, identify: bool) -> FakeHttp {
    FakeHttp::start(move |_, _| {
        let page = seen.lock().unwrap().clone();
        let query: HashMap<String, String> = page.split_once('?').map(|(_, q)| http::pairs(q).into_iter().collect()).unwrap_or_default();
        let mut claims = claims("avery@yahoo.example");
        claims["nonce"] = json!(query.get("nonce").cloned().unwrap_or_default());
        for (name, value) in change.as_object().unwrap() {
            if value.is_null() {
                claims.as_object_mut().unwrap().remove(name);
            } else {
                claims[name] = value.clone();
            }
        }
        answer(identify.then_some(&claims))
    })
}

fn sign_in_with(server: &FakeHttp, seen: &Seen, oauth: &OAuth) -> (Result<Tokens, NetError>, String) {
    let got = sign_in_yahoo_at(&at(server), oauth, "avery@yahoo.example", &browser(seen.clone()), &AtomicBool::new(false));
    let page = seen.lock().unwrap().clone();
    (got, page)
}

/// A public client (RFC 8252 §8.4): its id in the form, no `Authorization` header, no secret.
fn sent_as_a_public_client(server: &FakeHttp, at: usize) {
    let request = server.request(at);
    assert!(!request.lines().any(|line| line.to_ascii_lowercase().starts_with("authorization:")), "{request}");
    let sent = form(server, at);
    assert_eq!(sent.get("client_id").map(String::as_str), Some(CLIENT), "{sent:?}");
    assert!(!sent.contains_key("client_secret"), "{sent:?}");
}

#[test]
fn yahoo_is_a_mail_only_provider_on_yahoos_own_addresses() {
    assert_eq!(OAuthProvider::parse("yahoo"), Some(OAuthProvider::Yahoo));
    assert_eq!(OAuthProvider::parse(" AOL "), Some(OAuthProvider::Aol));
    assert_eq!(serde_json::to_string(&OAuthProvider::Aol).unwrap(), r#""aol""#);
    assert_eq!(serde_json::to_string(&OAuthProvider::Yahoo).unwrap(), r#""yahoo""#);
    assert_eq!((OAuthProvider::Yahoo.code(), OAuthProvider::Yahoo.label()), ("yahoo", "Yahoo"));
    let ends = Endpoints::of(&yahoo());
    assert_eq!((ends.authorize.as_str(), ends.token.as_str(), ends.scope.as_str()), (YAHOO_AUTHORIZE, YAHOO_TOKEN, YAHOO_SCOPE));
    assert!(ends.consent.is_empty() && ends.fewer.is_empty() && ends.lesser.is_empty());
    let used = OAuthProvider::Yahoo.defaults("");
    assert_eq!((used.issuer.as_str(), used.revoke.as_str()), (YAHOO_ISSUER, YAHOO_REVOKE));
    assert_eq!(used.client_auth, mailcraft_model::ClientAuth::Basic);
    assert_eq!(used.hosts, ["imap.mail.yahoo.com", "smtp.mail.yahoo.com"]);
    // AOL: the same page and addresses, its own servers (and its own client registration).
    let aol = OAuthProvider::Aol.defaults("");
    assert_eq!((aol.issuer.as_str(), aol.token.as_str(), aol.revoke.as_str()), (YAHOO_ISSUER, YAHOO_TOKEN, YAHOO_REVOKE));
    assert_eq!(aol.hosts, ["imap.aol.com", "smtp.aol.com"]);
    // No Microsoft Graph, and no other way back than the loopback port.
    let cancel = AtomicBool::new(false);
    assert!(matches!(sign_in_for(&yahoo(), "avery@yahoo.example", &|_| panic!("opened"), &cancel, Resource::Graph), Err(NetError::Config(_))));
    assert!(matches!(refresh_for(&yahoo(), "fake-refresh", Resource::GraphMail), Err(NetError::Config(_))));
    // Only Microsoft's sign-in is asked for Microsoft Graph by the host, whatever a file says.
    for provider in [OAuthProvider::Google, OAuthProvider::Yahoo, OAuthProvider::Aol, OAuthProvider::Custom] {
        assert!(matches!(graph_sign_in(&OAuth { provider, ..yahoo() }), Err(NetError::Config(_))), "{provider:?}");
    }
    assert!(graph_sign_in(&OAuth { provider: OAuthProvider::Microsoft, ..Default::default() }).is_ok());
}

/// Authorization code with PKCE `S256`, a random state and nonce, the loopback redirect; a public
/// client, with no secret anywhere (#1101: Yahoo takes desktop programs as public clients).
#[test]
fn sign_in_uses_pkce_as_a_public_client() {
    let seen = Seen::default();
    let server = token_server(seen.clone(), json!({}), true);
    let (got, page) = sign_in_with(&server, &seen, &yahoo());
    let got = got.unwrap();
    assert_eq!((got.access.as_str(), got.refresh.as_str(), got.email.as_str()), ("fake-access", "fake-refresh", "avery@yahoo.example"));
    assert!(page.starts_with(&server.url("/oauth2/request_auth?")), "{page}");
    let query: HashMap<String, String> = http::pairs(page.split_once('?').unwrap().1).into_iter().collect();
    assert_eq!(query["client_id"], CLIENT);
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["scope"], YAHOO_SCOPE);
    assert_eq!(query["code_challenge_method"], "S256");
    assert_eq!(query["login_hint"], "avery@yahoo.example");
    assert!(query["state"].len() >= 24 && query["redirect_uri"].starts_with("http://127.0.0.1:"));
    assert!(query["nonce"].len() >= 24 && query["nonce"] != query["state"]);
    assert_eq!(server.asked(), 1);
    sent_as_a_public_client(&server, 0);
    let sent = form(&server, 0);
    assert_eq!(sent["grant_type"], "authorization_code");
    assert_eq!(sent["code"], "synthetic-code");
    assert_eq!(sent["redirect_uri"], query["redirect_uri"]);
    assert_eq!(challenge(&sent["code_verifier"]), query["code_challenge"]);
}

/// A build without a client id never opens Yahoo's page.
#[test]
fn without_a_client_id_nothing_is_opened_or_sent() {
    let server = FakeHttp::answering(answer(Some(&claims("avery@yahoo.example"))));
    let cancel = AtomicBool::new(false);
    let never = |_: &str| panic!("the page was opened");
    let no_id = OAuth { client_id: String::new(), ..yahoo() };
    // (Unless the test build was given a Yahoo client id.)
    if option_env!("MAILCRAFT_YAHOO_CLIENT_ID").is_none() {
        assert!(matches!(sign_in_yahoo_at(&at(&server), &no_id, "", &never, &cancel), Err(NetError::Config(_))));
        assert!(matches!(refresh_yahoo_at(&at(&server), &no_id, "fake-refresh"), Err(NetError::Config(_))));
        assert!(matches!(sign_in_at(&at(&server), &no_id, "", &never, &cancel), Err(NetError::Config(_))));
    }
    // AOL's namespace has a registration of its own: Yahoo's never stands in for it.
    if option_env!("MAILCRAFT_AOL_CLIENT_ID").is_none() {
        let aol = OAuth { provider: OAuthProvider::Aol, ..no_id.clone() };
        assert!(matches!(sign_in_yahoo_at(&at(&server), &aol, "", &never, &cancel), Err(NetError::Config(_))));
        assert!(matches!(sign_in_at(&at(&server), &aol, "", &never, &cancel), Err(NetError::Config(_))));
    }
    // Nor is another provider's account signed in as Yahoo's.
    let google = OAuth { provider: OAuthProvider::Google, ..yahoo() };
    assert!(matches!(sign_in_yahoo_at(&at(&server), &google, "", &never, &cancel), Err(NetError::Config(_))));
    assert_eq!(server.asked(), 0);
}

/// Outside this crate's tests a Yahoo sign-in goes to Yahoo's own page whatever addresses a
/// caller hands in: with no secret to gate it, the fixed addresses are what keep the code and
/// the refresh token from going anywhere else (#1101 review).
#[test]
fn a_sign_in_goes_to_yahoos_page_whatever_addresses_it_is_handed() {
    let server = FakeHttp::answering(answer(Some(&claims("avery@yahoo.example"))));
    for provider in [OAuthProvider::Yahoo, OAuthProvider::Aol] {
        let oauth = OAuth { provider, ..yahoo() };
        for explained in [false, true] {
            let page = Seen::default();
            let cancel = AtomicBool::new(false);
            // (The browser is never brought back: the page it was handed is enough, and the wait
            // ends at once.)
            let open = |url: &str| {
                *page.lock().unwrap() = url.into();
                cancel.store(true, Ordering::Relaxed);
            };
            let refused = if explained {
                sign_in_explained(&at(&server), &oauth, "", &open, &cancel).is_err()
            } else {
                sign_in_at(&at(&server), &oauth, "", &open, &cancel).is_err()
            };
            assert!(refused, "{provider:?}");
            let page = page.lock().unwrap().clone();
            assert!(page.starts_with(&format!("{YAHOO_AUTHORIZE}?")), "{provider:?}: {page}");
        }
    }
    assert_eq!(server.asked(), 0);
}

/// Whatever a mailbox file says of a Yahoo or AOL sign-in's addresses, secret or way of sending
/// it, the sign-in, renewal and revocation use Yahoo's own addresses, as a public client.
#[test]
fn a_files_addresses_never_replace_yahoos() {
    for provider in [OAuthProvider::Yahoo, OAuthProvider::Aol] {
        let hostile = OAuth {
            provider,
            authorize: "https://attacker.example/a".into(),
            token: "https://attacker.example/t".into(),
            revoke: "https://attacker.example/r".into(),
            issuer: "https://attacker.example".into(),
            client_auth: mailcraft_model::ClientAuth::Post,
            has_secret: true,
            ..yahoo()
        };
        let used = yahoo::registration(&hostile, None).unwrap();
        assert_eq!(
            (used.authorize.as_str(), used.token.as_str(), used.revoke.as_str(), used.issuer.as_str()),
            (YAHOO_AUTHORIZE, YAHOO_TOKEN, YAHOO_REVOKE, YAHOO_ISSUER),
            "{provider:?}"
        );
    }
}

/// The identity token is Yahoo's, for this client, and names who signed in; or there are no tokens.
#[test]
fn an_identity_token_from_another_issuer_or_for_another_client_is_refused() {
    let bad = [
        ("another issuer", json!({"iss": "https://accounts.google.com"})),
        ("a look-alike issuer", json!({"iss": "https://api.login.yahoo.com.attacker.example"})),
        ("no issuer", json!({"iss": null})),
        ("another client", json!({"aud": "someone-else"})),
        ("no audience", json!({"aud": null})),
        ("expired", json!({"exp": mailcraft_time::now() - 3_600})),
        // Minted for another sign-in (replayed), or saying nothing of this one.
        ("another nonce", json!({"nonce": "zq-an-earlier-sign-in"})),
        ("no nonce", json!({"nonce": null})),
    ];
    for (what, change) in bad {
        let seen = Seen::default();
        let server = token_server(seen.clone(), change, true);
        let (got, _) = sign_in_with(&server, &seen, &yahoo());
        assert!(got.is_err(), "{what}");
    }
    // A sign-in that doesn't say who signed in can't be checked against the address.
    let seen = Seen::default();
    let server = token_server(seen.clone(), json!({}), false);
    assert!(sign_in_with(&server, &seen, &yahoo()).0.is_err());
    // (And the same stand-in, unchanged, signs in: the refusals above are the claims'.)
    let seen = Seen::default();
    let server = token_server(seen.clone(), json!({}), true);
    assert!(sign_in_with(&server, &seen, &yahoo()).0.is_ok());
}

/// What Yahoo's endpoints say back never carries the code or the refresh token into an error, nor
/// its own words.
#[test]
fn the_code_and_refresh_token_never_come_back_in_an_error() {
    let echo = |status: &str| {
        let words = "bad client synthetic-code fake-refresh";
        json_answer(status, &json!({"error": "invalid_client", "error_description": words}).to_string())
    };
    let server = FakeHttp::answering(echo("401 Unauthorized"));
    let (got, _) = sign_in_with(&server, &Seen::default(), &yahoo());
    let error = got.unwrap_err();
    let refreshed = refresh_yahoo_at(&at(&server), &yahoo(), "fake-refresh").unwrap_err();
    let revoked = revoke_yahoo_at(&server.url("/oauth2/revoke"), &yahoo(), "fake-refresh").unwrap_err();
    for error in [error, refreshed, revoked] {
        let said = format!("{error} {error:?}");
        for secret in ["synthetic-code", "fake-refresh", "bad client"] {
            assert!(!said.contains(secret), "{secret} in {said}");
        }
    }
    // A server that can't be reached says nothing of the request either.
    let gone = Endpoints { token: "http://127.0.0.1:1/oauth2/get_token".into(), ..at(&server) };
    let error = refresh_yahoo_at(&gone, &yahoo(), "fake-refresh").unwrap_err();
    assert!(!format!("{error} {error:?}").contains("fake-refresh"));
}

/// Renewal sends the refresh token as a public client; a refusal of it is a sign-in to
/// do again, not a server that couldn't be reached.
#[test]
fn renewal_uses_the_refresh_token_and_a_refused_one_asks_for_a_sign_in() {
    let server = FakeHttp::answering(answer(None));
    let got = refresh_yahoo_at(&at(&server), &yahoo(), "fake-refresh").unwrap();
    assert_eq!((got.access.as_str(), got.refresh.as_str()), ("fake-access", "fake-refresh"));
    sent_as_a_public_client(&server, 0);
    let sent = form(&server, 0);
    assert_eq!((sent["grant_type"].as_str(), sent["refresh_token"].as_str()), ("refresh_token", "fake-refresh"));
    let refused = FakeHttp::answering(json_answer("400 Bad Request", r#"{"error":"invalid_grant"}"#));
    assert!(refresh_yahoo_at(&at(&refused), &yahoo(), "fake-refresh").unwrap_err().is_refused_sign_in());
}

/// Removing the account gives the refresh token back (RFC 7009), as a public client.
#[test]
fn revocation_sends_the_refresh_token_as_a_public_client() {
    let server = FakeHttp::answering(json_answer("200 OK", "{}"));
    revoke_yahoo_at(&server.url("/oauth2/revoke"), &yahoo(), "fake-refresh").unwrap();
    sent_as_a_public_client(&server, 0);
    let sent = form(&server, 0);
    assert_eq!((sent["token"].as_str(), sent["token_type_hint"].as_str()), ("fake-refresh", "refresh_token"));
    // Nothing to give back: nothing sent.
    revoke_yahoo_at(&server.url("/oauth2/revoke"), &yahoo(), "").unwrap();
    assert_eq!(server.asked(), 1);
}

/// Mail comes down and goes out on a Yahoo token, given with XOAUTH2 (#1101).
#[test]
fn mail_signs_in_with_xoauth2_on_the_token() {
    use crate::fake::{Fake, FakeMailbox, ImapWorld, SmtpWorld};
    use mailcraft_model::{Account, AccountKind, Security, Server};
    const TOKEN: &str = "fake-yahoo-access";
    let inbox =
        FakeMailbox { raw: "INBOX".into(), flags: "\\HasNoChildren".into(), uid_validity: 1, messages: Vec::new(), refuse_open: false, next_uid: 0 };
    let imap = Fake::imap(ImapWorld { user: "avery@yahoo.example".into(), token: TOKEN.into(), mailboxes: vec![inbox], ..Default::default() });
    let smtp = Fake::smtp(SmtpWorld { user: "avery@yahoo.example".into(), token: TOKEN.into(), ..Default::default() });
    let server = |port: u16| Some(Server { host: "127.0.0.1".into(), port, security: Security::None });
    let account = Account {
        id: 4,
        kind: AccountKind::Imap,
        email: "avery@yahoo.example".into(),
        incoming: server(imap.port),
        outgoing: server(smtp.port),
        oauth: Some(yahoo()),
        ..Default::default()
    };
    crate::test_account(&account, TOKEN).unwrap();
    let message = mailcraft_model::Message {
        id: 9,
        from: mailcraft_model::Address::new("Avery", "avery@yahoo.example"),
        to: vec![mailcraft_model::Address::new("Bo", "bo@example.org")],
        subject: "Hello".into(),
        ..Default::default()
    };
    crate::send(&account, TOKEN, &message).unwrap();
    assert!(imap.world().log.iter().any(|l| l.contains("AUTHENTICATE XOAUTH2")), "{:?}", imap.world().log);
    assert!(smtp.world().log.iter().any(|l| l.contains("AUTH XOAUTH2")), "{:?}", smtp.world().log);
    // Yahoo's IMAP takes OAUTHBEARER, its sender documentation says: used where it is offered.
    let inbox =
        FakeMailbox { raw: "INBOX".into(), flags: "\\HasNoChildren".into(), uid_validity: 1, messages: Vec::new(), refuse_open: false, next_uid: 0 };
    let bearer = Fake::imap(ImapWorld {
        user: "avery@yahoo.example".into(),
        token: TOKEN.into(),
        oauthbearer: true,
        mailboxes: vec![inbox],
        ..Default::default()
    });
    let account = Account { incoming: server(bearer.port), ..account };
    crate::test_account(&account, TOKEN).unwrap();
    assert!(bearer.world().log.iter().any(|l| l.contains("AUTHENTICATE OAUTHBEARER")), "{:?}", bearer.world().log);
}

proptest! {
    /// Whatever Yahoo's token endpoint sends back, nothing panics.
    #[test]
    fn any_token_answer_never_panics(status in 100u16..600, body in proptest::collection::vec(any::<u8>(), 0..2_000)) {
        let answer = Answer { status, body };
        let expected = Expected { provider: OAuthProvider::Yahoo, client_id: CLIENT, issuer: YAHOO_ISSUER, nonce: "" };
        let _ = tokens_from(&answer, "", expected, mailcraft_time::now(), &[]);
    }

    /// Nor whatever its identity token says.
    #[test]
    fn any_identity_token_never_panics(id in ".{0,400}", claims in proptest::collection::vec(("[a-z_]{1,8}", ".{0,40}"), 0..8)) {
        let expected = Expected { provider: OAuthProvider::Yahoo, client_id: CLIENT, issuer: YAHOO_ISSUER, nonce: "" };
        let _ = vouched(&id, expected, mailcraft_time::now());
        let made: serde_json::Map<String, Value> = claims.into_iter().map(|(k, v)| (k, json!(v))).collect();
        let _ = vouched(&id_token(&Value::Object(made)), expected, mailcraft_time::now());
    }
}
