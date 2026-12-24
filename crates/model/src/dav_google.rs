// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Google Calendar over CalDAV, for an account that signs in with Google: where it is, and the
//! rules that keep its sign-in to that one place.
//!
//! Google's CalDAV service takes no password, only the account's Google sign-in (a bearer token),
//! and it is at one fixed origin, [`GOOGLE_CALDAV_ORIGIN`]. So the calendars of a Google account
//! are not settings the owner types: the account's one home is made from its address
//! ([`google_calendar_home`]), and every address read under it must be under
//! [`GOOGLE_CALDAV_ROOT`] ([`is_google_caldav`]). Everything else about passwords stays as it is:
//! [`crate::origin_of`] still names no origin for Google's hosts, so no password is ever held for,
//! asked for or sent to them, and a token goes to this origin alone.

/// The one origin a Google account's calendars are read from, and the only one its token goes to.
pub const GOOGLE_CALDAV_ORIGIN: &str = "https://apidata.googleusercontent.com";
/// Every address of Google's CalDAV service is under this.
pub const GOOGLE_CALDAV_ROOT: &str = "https://apidata.googleusercontent.com/caldav/v2/";
/// The permission a Google sign-in needs for its calendars (read and write).
pub const GOOGLE_CALENDAR_SCOPE: &str = "https://www.googleapis.com/auth/calendar";

/// Longest address under the root that is followed.
const MAX_ADDRESS: usize = 2048;

/// The calendar home of the Google account at `email`: Google's CalDAV service lists every
/// calendar of the account there (its own, the ones it subscribed to). `None` for an address
/// that isn't one.
pub fn google_calendar_home(email: &str) -> Option<String> {
    let email = email.trim().to_ascii_lowercase();
    let (local, domain) = email.split_once('@')?;
    let fine = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b"._+-!$&'*=^`{|}~".contains(&b));
    if email.len() > 254 || !fine(local) || !fine(domain) || domain.contains('@') || !domain.contains('.') {
        return None;
    }
    Some(format!("{GOOGLE_CALDAV_ROOT}{local}%40{domain}/"))
}

/// Whether `address` is one of Google's CalDAV service: on [`GOOGLE_CALDAV_ORIGIN`], under
/// [`GOOGLE_CALDAV_ROOT`], with no port, user name, query, fragment or dot segment, and no character an
/// address doesn't hold. What a Google account's calendars may be read from, and nothing else.
pub fn is_google_caldav(address: &str) -> bool {
    if address.len() > MAX_ADDRESS || address.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return false;
    }
    let Some(origin) = address.get(..GOOGLE_CALDAV_ORIGIN.len()) else { return false };
    if !origin.eq_ignore_ascii_case(GOOGLE_CALDAV_ORIGIN) {
        return false;
    }
    let Some(path) = address.get(GOOGLE_CALDAV_ORIGIN.len()..) else { return false };
    let Some(rest) = path.strip_prefix("/caldav/v2/") else { return false };
    // (The origin is matched whole and followed by the path, so no user name can be in front.)
    !rest.contains(['?', '#', '\\'])
        && rest.split('/').all(|seg| {
            let seg = seg.to_ascii_lowercase();
            seg != "." && seg != ".." && seg != "%2e" && seg != "%2e%2e" && seg != ".%2e" && seg != "%2e."
        })
}

/// The origin `address` is read from under the rules of a server that is Google's (`google`) or
/// not: Google's one origin for an address of its CalDAV service, else [`crate::origin_of`]
/// (which names none for Google's hosts).
pub fn dav_origin(google: bool, address: &str) -> Option<String> {
    if google { is_google_caldav(address).then(|| GOOGLE_CALDAV_ORIGIN.to_string()) } else { crate::origin_of(address) }
}

/// Whether a Google sign-in whose token answer stated `granted_scope` covers the calendars. An
/// answer that stated none was for what was asked (RFC 6749 §5.1): the server says the rest.
/// Whether a Google sign-in's granted scopes name the calendar: it was asked for and given.
pub fn calendar_named(granted_scope: &str) -> bool {
    granted_scope.split_ascii_whitespace().any(|scope| scope == GOOGLE_CALENDAR_SCOPE)
}

/// Whether a Google sign-in's granted scopes (as its token answer gave them) allow the calendar;
/// an answer that named none is taken to allow what was asked for.
pub fn calendar_granted(granted_scope: &str) -> bool {
    let granted = granted_scope.trim();
    granted.is_empty() || granted.split_ascii_whitespace().any(|scope| scope == GOOGLE_CALENDAR_SCOPE)
}

impl crate::Account {
    /// Whether the account's calendars are Google Calendar's, read with its Google sign-in: a mail
    /// account (Gmail's IMAP) that signs in with Google and its calendar settings say so. Settings that say so for any other
    /// account are never used (no token of another provider, and no password, goes to Google).
    /// The one place this is decided.
    pub fn google_calendar(&self) -> bool {
        self.may_have_dav()
            && self.kind == crate::AccountKind::Imap
            && self.oauth.as_ref().is_some_and(|o| o.provider == crate::OAuthProvider::Google)
            && self.dav.as_ref().is_some_and(|d| d.google)
    }
}

#[cfg(test)]
#[path = "dav_google_tests.rs"]
mod dav_google_tests;
