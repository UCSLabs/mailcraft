// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Yahoo sign-in for Yahoo Mail and AOL Mail over IMAP and SMTP (#1101). AOL signs in on the same
//! page with a client registration of its own (`MAILCRAFT_AOL_CLIENT_ID`): Yahoo's
//! sender documentation asks for "a separate set of client credentials for each namespace".
//!
//! Yahoo's addresses come from its discovery document
//! (`https://api.login.yahoo.com/.well-known/openid-configuration`): authorization code with PKCE
//! `S256`, a random state, the system browser and a loopback redirect, as for an own identity
//! provider ([`super::custom`], whose flow this is). MailCraft is a public client (RFC 8252 §8.4):
//! a program on the owner's computer can't keep a secret, so none is built in or sent, and PKCE
//! alone binds the code to this sign-in.
//!
//! Without a client id built in (`MAILCRAFT_YAHOO_CLIENT_ID`, `MAILCRAFT_AOL_CLIENT_ID`) or handed
//! in by the host, nothing here signs in: those accounts use an app password, as before. The
//! addresses are always Yahoo's own (a stand-in only in this crate's tests).
//!
//! The page is given a fresh `nonce` each time, which the identity token has to carry back.
//!
//! The identity token has to be Yahoo's (`iss`) and for this client (`aud`), and has to say who
//! signed in, or the sign-in brings no tokens ([`super::vouched`]).

use mailcraft_i18n::said;
use mailcraft_model::OAuthDefaults;

use super::*;

const YAHOO_CLIENT_ID: &str = match option_env!("MAILCRAFT_YAHOO_CLIENT_ID") {
    Some(id) => id,
    None => "",
};
const AOL_CLIENT_ID: &str = match option_env!("MAILCRAFT_AOL_CLIENT_ID") {
    Some(id) => id,
    None => "",
};

/// What a Yahoo or AOL sign-in uses: Yahoo's addresses (`stand_in`'s sign-in and token addresses
/// in their place, in this crate's tests alone), the client id the host handed in or the build's
/// for the account's namespace. An error, and nothing sent, without one.
pub(super) fn registration(oauth: &OAuth, stand_in: Option<&Endpoints>) -> Result<OAuthDefaults, NetError> {
    let built_in = match oauth.provider {
        OAuthProvider::Yahoo => YAHOO_CLIENT_ID,
        OAuthProvider::Aol => AOL_CLIENT_ID,
        _ => return Err(NetError::Config(said!("this account doesn't sign in with Yahoo"))),
    };
    let mut used = oauth.effective();
    if used.client_id.is_empty() {
        used.client_id = built_in.trim().to_string();
    }
    if used.client_id.is_empty() {
        return Err(NetError::Config(said!("Yahoo sign-in isn't available in this build: use an app password")));
    }
    if used.client_id.len() > 200 || !used.client_id.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(NetError::Config(said!("MailCraft's Yahoo client id is invalid")));
    }
    if cfg!(test)
        && let Some(stand_in) = stand_in
    {
        used.authorize = stand_in.authorize.trim().to_string();
        used.token = stand_in.token.trim().to_string();
    }
    Ok(used)
}

/// Sign the owner in on Yahoo's page and bring back tokens for the account's mail servers. As for
/// [`sign_in`]: `open` is given the page's address, the wait is five minutes at most, and
/// `cancel` ends it.
pub fn sign_in_yahoo(oauth: &OAuth, login_hint: &str, open: &dyn Fn(&str), cancel: &AtomicBool) -> Result<Tokens, NetError> {
    signed_in(None, oauth, login_hint, open, cancel, SIGN_IN_TIMEOUT).map_err(|refused| refused.error)
}

/// [`sign_in_yahoo`], saying how a sign-in that brought no tokens ended ([`SignInEnd`]).
pub fn sign_in_yahoo_explained(oauth: &OAuth, login_hint: &str, open: &dyn Fn(&str), cancel: &AtomicBool) -> Result<Tokens, SignInEnd> {
    signed_in(None, oauth, login_hint, open, cancel, SIGN_IN_TIMEOUT).map_err(SignInEnd::from)
}

/// [`sign_in_yahoo`] at a stand-in's addresses.
#[cfg(test)]
pub(super) fn sign_in_yahoo_at(
    endpoints: &Endpoints,
    oauth: &OAuth,
    login_hint: &str,
    open: &dyn Fn(&str),
    cancel: &AtomicBool,
) -> Result<Tokens, NetError> {
    signed_in(Some(endpoints), oauth, login_hint, open, cancel, SIGN_IN_TIMEOUT).map_err(|refused| refused.error)
}

fn signed_in(
    stand_in: Option<&Endpoints>,
    oauth: &OAuth,
    login_hint: &str,
    open: &dyn Fn(&str),
    cancel: &AtomicBool,
    patience: Duration,
) -> Result<Tokens, Refused> {
    let used = registration(oauth, stand_in)?;
    let tokens = custom::signed_in(&used, "", login_hint, open, cancel, patience)?;
    // Who signed in is checked against the address (the owner picks the account on the page): a
    // sign-in that doesn't say can't be.
    if tokens.email.trim().is_empty() {
        return Err(NetError::Proto(ProtoError::Auth(said!("Yahoo didn't say which account signed in"))).into());
    }
    Ok(tokens)
}

/// Renew a Yahoo or AOL access token with the refresh token. `ProtoError::Auth`: Yahoo no longer
/// takes it, and the owner has to sign in again.
pub fn refresh_yahoo(oauth: &OAuth, refresh_token: &str) -> Result<Tokens, NetError> {
    custom::renewed(&registration(oauth, None)?, "", refresh_token)
}

/// [`refresh_yahoo`] at a stand-in's token address.
#[cfg(test)]
pub(super) fn refresh_yahoo_at(endpoints: &Endpoints, oauth: &OAuth, refresh_token: &str) -> Result<Tokens, NetError> {
    custom::renewed(&registration(oauth, Some(endpoints))?, "", refresh_token)
}

/// Give a refresh token back to Yahoo (RFC 7009) when the account is removed. Nothing is sent
/// without one.
pub fn revoke_yahoo(oauth: &OAuth, refresh_token: &str) -> Result<(), NetError> {
    custom::given_back(&registration(oauth, None)?, "", refresh_token)
}

/// [`revoke_yahoo`] at a stand-in's revocation address.
#[cfg(test)]
pub(super) fn revoke_yahoo_at(endpoint: &str, oauth: &OAuth, refresh_token: &str) -> Result<(), NetError> {
    let mut used = registration(oauth, None)?;
    used.revoke = endpoint.to_string();
    custom::given_back(&used, "", refresh_token)
}
