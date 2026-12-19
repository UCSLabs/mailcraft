// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Yahoo sign-in for Yahoo Mail and AOL Mail over IMAP and SMTP (#1101).
//!
//! Yahoo's addresses come from its discovery document
//! (`https://api.login.yahoo.com/.well-known/openid-configuration`): authorization code with PKCE
//! `S256`, a random state, the system browser and a loopback redirect, as for an own identity
//! provider ([`super::custom`], whose flow this is). Yahoo takes no public client: the build's
//! client secret goes in the `Authorization` header (`client_secret_basic`, RFC 6749 §2.3.1), to
//! the token and revocation addresses alone, and never into an error or a log.
//!
//! Without a client id built in (`MAILCRAFT_YAHOO_CLIENT_ID`) or handed in, nothing here signs in:
//! Yahoo and AOL accounts use an app password, as before.
//!
//! The identity token has to be Yahoo's (`iss`) and for this client (`aud`), and has to say who
//! signed in, or the sign-in brings no tokens ([`super::vouched`]).

use mailcraft_i18n::said;
use mailcraft_model::OAuthDefaults;
use mailcraft_model::oauth::YAHOO_REVOKE;

use super::*;

const YAHOO_CLIENT_ID: &str = match option_env!("MAILCRAFT_YAHOO_CLIENT_ID") {
    Some(id) => id,
    None => "",
};

/// What a Yahoo sign-in uses: Yahoo's addresses (`endpoints`' sign-in and token addresses in
/// their place, when it gives them: a stand-in, in tests), the account's client id or the build's,
/// and a secret that can be sent. An error, and nothing sent, without either.
fn registration(oauth: &OAuth, endpoints: Option<&Endpoints>, client_secret: &str) -> Result<OAuthDefaults, NetError> {
    if oauth.provider != OAuthProvider::Yahoo {
        return Err(NetError::Config(said!("this account doesn't sign in with Yahoo")));
    }
    let mut used = oauth.effective();
    if used.client_id.is_empty() {
        used.client_id = YAHOO_CLIENT_ID.trim().to_string();
    }
    if used.client_id.is_empty() || client_secret.is_empty() {
        return Err(NetError::Config(said!("Yahoo sign-in isn't available in this build: use an app password")));
    }
    if used.client_id.len() > 200 || !used.client_id.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(NetError::Config(said!("MailCraft's Yahoo client id is invalid")));
    }
    if client_secret.len() > 512 || !client_secret.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(NetError::Config(said!("MailCraft's Yahoo client secret is invalid")));
    }
    if let Some(endpoints) = endpoints {
        if !endpoints.authorize.trim().is_empty() {
            used.authorize = endpoints.authorize.trim().to_string();
        }
        if !endpoints.token.trim().is_empty() {
            used.token = endpoints.token.trim().to_string();
        }
    }
    Ok(used)
}

/// Sign the owner in on Yahoo's page (at `endpoints`) and bring back tokens for Yahoo's and AOL's
/// mail servers. As for [`sign_in`]: `open` is given the page's address, the wait is five minutes
/// at most, and `cancel` ends it.
pub fn sign_in_yahoo_at(
    endpoints: &Endpoints,
    oauth: &OAuth,
    client_secret: &str,
    login_hint: &str,
    open: &dyn Fn(&str),
    cancel: &AtomicBool,
) -> Result<Tokens, NetError> {
    sign_in_yahoo_refused(endpoints, oauth, client_secret, login_hint, open, cancel, SIGN_IN_TIMEOUT).map_err(|refused| refused.error)
}

/// [`sign_in_yahoo_at`], saying how a sign-in that brought no tokens ended ([`SignInEnd`]).
pub fn sign_in_yahoo_explained_at(
    endpoints: &Endpoints,
    oauth: &OAuth,
    client_secret: &str,
    login_hint: &str,
    open: &dyn Fn(&str),
    cancel: &AtomicBool,
) -> Result<Tokens, SignInEnd> {
    sign_in_yahoo_refused(endpoints, oauth, client_secret, login_hint, open, cancel, SIGN_IN_TIMEOUT).map_err(SignInEnd::from)
}

pub(super) fn sign_in_yahoo_refused(
    endpoints: &Endpoints,
    oauth: &OAuth,
    client_secret: &str,
    login_hint: &str,
    open: &dyn Fn(&str),
    cancel: &AtomicBool,
    patience: Duration,
) -> Result<Tokens, Refused> {
    let used = registration(oauth, Some(endpoints), client_secret)?;
    let tokens = custom::signed_in(&used, client_secret, login_hint, open, cancel, patience)?;
    // Who signed in is checked against the address (the owner picks the account on the page): a
    // sign-in that doesn't say can't be.
    if tokens.email.trim().is_empty() {
        return Err(NetError::Proto(ProtoError::Auth(said!("Yahoo didn't say which account signed in"))).into());
    }
    Ok(tokens)
}

/// Renew a Yahoo access token with the refresh token. `ProtoError::Auth`: Yahoo no longer takes
/// it, and the owner has to sign in again.
pub fn refresh_yahoo_at(endpoints: &Endpoints, oauth: &OAuth, client_secret: &str, refresh_token: &str) -> Result<Tokens, NetError> {
    let used = registration(oauth, Some(endpoints), client_secret)?;
    custom::renewed(&used, client_secret, refresh_token)
}

/// Give a refresh token back to Yahoo (RFC 7009) when the account is removed. Nothing is sent
/// without one.
pub fn revoke_yahoo(oauth: &OAuth, client_secret: &str, refresh_token: &str) -> Result<(), NetError> {
    revoke_yahoo_at(YAHOO_REVOKE, oauth, client_secret, refresh_token)
}

/// [`revoke_yahoo`] at `endpoint` (a stand-in on this computer, in tests).
pub(super) fn revoke_yahoo_at(endpoint: &str, oauth: &OAuth, client_secret: &str, refresh_token: &str) -> Result<(), NetError> {
    let mut used = registration(oauth, None, client_secret)?;
    used.revoke = endpoint.to_string();
    custom::given_back(&used, client_secret, refresh_token)
}
