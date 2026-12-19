// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! New Yahoo and AOL accounts (#1101): Yahoo's page first only in a build with Yahoo's client id,
//! an app password beside it; without one, the app password as before. Every address, client and
//! secret here is made up; nothing is signed in to.

use super::*;

const CLIENT: &str = "stand-in-yahoo-client";
const AOL_CLIENT: &str = "stand-in-aol-client";

fn registered() -> MailApp {
    let mut app = app(false);
    app.services.yahoo_client_id = CLIENT.into();
    app.services.yahoo_client_secret = "stand-in-yahoo-secret".into();
    app.services.aol_client_id = AOL_CLIENT.into();
    app.services.aol_client_secret = "stand-in-aol-secret".into();
    app
}

#[test]
fn a_build_without_yahoos_client_id_sets_yahoo_and_aol_up_with_an_app_password_as_before() {
    for (email, host) in [("avery@yahoo.com", "imap.mail.yahoo.com"), ("avery@aol.com", "imap.aol.com")] {
        let mut app = app(false);
        let signed_in = sign_ins(&mut app, None);
        checks(&mut app, None);
        let mut h = open(app, json!({"email": email}));
        click(&mut h, "Connect");
        assert_eq!(page(&h), Some(Page::Password), "{email}");
        assert_eq!(wizard(&h).unwrap().incoming.host, host);
        assert!(wizard(&h).unwrap().oauth.is_none());
        assert!(!says(&h, "Sign in with Yahoo"), "{email}");
        assert!(h.query_by_role(Role::PasswordInput).is_some(), "{email}");
        assert!(signed_in.lock().unwrap().is_empty());
    }
}

#[test]
fn with_yahoos_client_id_a_yahoo_or_aol_account_signs_in_on_yahoos_page_first() {
    for (email, provider, client) in [("avery@yahoo.com", OAuthProvider::Yahoo, CLIENT), ("avery@aol.com", OAuthProvider::Aol, AOL_CLIENT)] {
        let mut app = registered();
        let signed_in = sign_ins(&mut app, None);
        let checked = checks(&mut app, None);
        let mut h = open(app, json!({"email": email}));
        click(&mut h, "Connect");
        assert_eq!(page(&h), Some(Page::Password), "{email}");
        assert!(says(&h, "Sign in with Yahoo") && says(&h, "Use an app password instead"), "{email}");
        assert!(h.query_by_role(Role::PasswordInput).is_none(), "{email}");
        click(&mut h, "Sign in with Yahoo");
        assert_eq!(page(&h), Some(Page::SignIn), "{email}");
        // (AOL's namespace has a registration of its own, never Yahoo's.)
        assert_eq!(wizard(&h).unwrap().oauth.as_ref().map(|o| o.provider), Some(provider));
        let asked = signed_in.lock().unwrap();
        assert_eq!((asked.len(), asked[0].1.as_str()), (1, client), "{email}");
        assert!(checked.lock().unwrap().is_empty());
    }
}

#[test]
fn an_app_password_stays_a_choice_beside_yahoo_sign_in() {
    let mut app = registered();
    let signed_in = sign_ins(&mut app, None);
    checks(&mut app, None);
    let mut h = open(app, json!({"email": "avery@yahoo.com"}));
    click(&mut h, "Connect");
    click(&mut h, "Use an app password instead");
    assert_eq!(page(&h), Some(Page::Password));
    assert!(wizard(&h).unwrap().yahoo_app_password_selected);
    assert!(wizard(&h).unwrap().oauth.is_none());
    assert!(!says(&h, "Sign in with Yahoo"));
    assert!(h.query_by_role(Role::PasswordInput).is_some());
    assert!(signed_in.lock().unwrap().is_empty());
}

/// A build with Yahoo's registration and not AOL's offers Yahoo's page to Yahoo accounts alone:
/// an AOL account is set up with an app password, as before.
#[test]
fn an_aol_account_needs_aols_own_registration() {
    let mut app = registered();
    app.services.aol_client_id.clear();
    let signed_in = sign_ins(&mut app, None);
    checks(&mut app, None);
    let mut h = open(app, json!({"email": "avery@aol.com"}));
    click(&mut h, "Connect");
    assert_eq!(page(&h), Some(Page::Password));
    assert!(!says(&h, "Sign in with Yahoo"));
    assert!(h.query_by_role(Role::PasswordInput).is_some());
    assert!(signed_in.lock().unwrap().is_empty());
}
