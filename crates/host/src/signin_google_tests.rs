// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Google's sign-in on a phone: which client it goes with, and how it is renewed.

use mailcraft_model::{OAuth, OAuthProvider};

use crate::signin::{Endpoints, NetError, google_oauth, renew_with};

/// A closed port: a request that is sent at all fails as unreachable, not as a missing registration.
fn nowhere() -> Endpoints {
    let port = std::net::TcpListener::bind("127.0.0.1:0").and_then(|l| l.local_addr()).map_or(1, |a| a.port());
    let at = format!("http://127.0.0.1:{port}/");
    Endpoints { authorize: at.clone(), token: at, scope: "https://mail.google.com/ openid email".into(), ..Default::default() }
}

#[test]
fn no_id_is_no_registration() {
    assert!(google_oauth("").is_none() && google_oauth("  ").is_none());
    let oauth = google_oauth(" 0000-placeholder.apps.googleusercontent.com ").unwrap();
    assert_eq!((oauth.provider, oauth.client_id.as_str()), (OAuthProvider::Google, "0000-placeholder.apps.googleusercontent.com"));
}

#[test]
fn a_google_sign_in_is_renewed_with_the_phones_client_and_needs_no_secret() {
    let account = OAuth { provider: OAuthProvider::Google, ..Default::default() };
    let sent = renew_with("0000-placeholder.apps.googleusercontent.com", &nowhere(), &account, "r").unwrap_err();
    assert!(sent.is_unreachable(), "{sent:?}");
    // A phone's build with no client renews nothing (the desktop's needs its own id and secret).
    let none = renew_with("", &nowhere(), &account, "r").unwrap_err();
    assert!(matches!(none, NetError::Config(_)), "{none:?}");
}
