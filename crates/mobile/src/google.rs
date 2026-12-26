// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Google accounts on the phone: Sign in with Google, signing in again, and Remove Account with the
//! sign-in given back at Google. The page, the redirect and the tokens are the host's
//! (`mailcraft_host::signin`); an account is in with its sign-in, or neither is.
//!
//! The account is an IMAP one at Gmail's servers, as the desktop makes it. Only mail is asked for:
//! the phone keeps no Google calendar or contacts in step yet.

use mailcraft_host::signin::{self, Endpoints};
use mailcraft_model::{Account, OAuth, OAuthProvider, Server};
use serde_json::json;

use crate::accounts::{SignInOutcome, SignIns, add_new, failed, let_go, take_back};
use crate::events::EventSink;
use crate::limits::DownloadSettings;
use crate::{Core, CoreError, Event};

/// What is said when the phone's store won't let go of an account's sign-in: the account stays too.
const SIGN_IN_STAYS: &str = "the account wasn't removed: its sign-in couldn't be removed from this phone's secure store";

/// Whether `a` signs in with Google on this phone.
pub(crate) fn is_google(a: &Account) -> bool {
    !a.is_shared() && a.archive_of.is_none() && a.oauth.as_ref().is_some_and(|o| o.provider == OAuthProvider::Google)
}

fn new_account(address: &str, name: &str) -> serde_json::Value {
    #[cfg(any(not(feature = "e2e"), test))]
    let servers = {
        let preset = mailcraft_model::provider::google(true);
        [preset.incoming, preset.outgoing]
    };
    #[cfg(all(feature = "e2e", not(test)))]
    let servers = crate::e2e::google_servers();
    let [incoming, outgoing] = &servers;
    let server = |s: &Server| json!({"host": s.host, "port": s.port, "security": s.security.code()});
    json!({
        "email": address, "username": address, "name": name, "displayName": name, "auth": "oauth2", "provider": "google",
        "incoming": server(incoming), "outgoing": server(outgoing),
        "keepOffline": crate::settings::MOBILE_KEEP_OFFLINE,
    })
}

/// A sign-in Google has given that no account here has yet. Dropped before one has it (refused, called
/// off, somebody else's), the app is told that it stands at Google: it isn't given back there, as that
/// would end the owner's sign-ins on other devices too.
pub(crate) struct Given(Option<EventSink>);

impl Given {
    pub(crate) fn kept(mut self) {
        self.0 = None;
    }
}

impl Drop for Given {
    fn drop(&mut self) {
        if let Some(sink) = self.0.take() {
            sink.push(Event::GoogleAccessRemains);
        }
    }
}

impl SignIns {
    /// The client this build signs in to Google with, when it has one.
    pub(crate) fn google(&self) -> Option<OAuth> {
        #[cfg(test)]
        if let Some(id) = self.google_id.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone() {
            return signin::google_oauth(&id);
        }
        signin::google_oauth(signin::GOOGLE_CLIENT_ID)
    }

    /// Whether the Google user of `refresh` is the one of an account in `others`: Google is asked whose
    /// it is, by the address it has now. `None` when it doesn't say. Blocks.
    fn shared_with(&self, refresh: &str, others: &[String]) -> Option<bool> {
        if others.is_empty() {
            return Some(false);
        }
        let oauth = self.google()?;
        #[cfg(test)]
        let _allowed = mailcraft_net::graph::standin::allow_loopback_tokens();
        match signin::renew_with(&oauth.client_id, &self.at(Endpoints::of(&oauth)), &oauth, refresh) {
            Ok(tokens) => signin::signed_in_address(&tokens).map(|now| others.iter().any(|other| other.eq_ignore_ascii_case(now.trim()))),
            // (It is over already: giving it back takes nothing from anybody.)
            Err(e) if e.is_refused_sign_in() => Some(false),
            Err(_) => None,
        }
    }

    /// Give the sign-in of `refresh` back at Google; false when Google didn't say it is gone. Blocks.
    fn revoke(&self, refresh: &str) -> bool {
        #[cfg(test)]
        {
            let mut asked = self.revoked.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            asked.push(refresh.to_string());
            !self.revoking_fails.load(std::sync::atomic::Ordering::Relaxed)
        }
        #[cfg(not(test))]
        signin::revoke_google(refresh).is_ok()
    }
}

#[uniffi::export]
impl Core {
    /// Whether this build can sign in with Google: one without a client registered for the phone
    /// can't, and the app then doesn't offer it.
    pub fn google_sign_in_offered(&self) -> bool {
        self.signins.google().is_some()
    }

    /// Add a Google account: as [`Core::sign_in_microsoft`], on Google's page. The account is for the
    /// address Google names, whatever was typed; an account the owner had signs in again.
    pub async fn sign_in_google(&self, email: String, settings: DownloadSettings) -> Result<SignInOutcome, CoreError> {
        let (address, tokens) = match self.provider_sign_in(OAuthProvider::Google, signin::hint_of(&email)).await? {
            Ok(signed) => signed,
            Err(outcome) => return Ok(outcome),
        };
        let given = self.given();
        let name = tokens.name.clone();
        let (for_call, called) = (address.clone(), name.clone());
        let (platform, sync, lang) = (self.native.clone(), self.sync.clone(), self.lang());
        // One job on the session's thread: the account and its sign-in, or neither.
        let added = self
            .call(move |s| {
                let known = s.mailbox.accounts.iter().find(|a| is_google(a) && a.email.trim().eq_ignore_ascii_case(&for_call)).map(|a| a.id);
                let limits_before = s.mailbox.device_limits;
                let account = match known {
                    Some(id) => id,
                    None => add_new(s, &new_account(&for_call, &called), settings)?,
                };
                let kept = s.mailbox.account(account).cloned().ok_or(CoreError::Internal)?;
                let before = if sync.remembers() { signin::kept_for(platform.as_ref(), &kept) } else { None };
                let refused = match sync.remembers().then(|| signin::keep_for(platform.as_ref(), &kept, Some(&tokens.refresh))) {
                    Some(Err(why)) => Some(why.to_string()),
                    _ => crate::sync_api::adopt_refusal(lang, sync.adopt(s, account, tokens)),
                };
                let Some(why) = refused else {
                    given.kept();
                    return Ok(Ok(account));
                };
                // Nothing of a refused sign-in stays: what was kept before is put back.
                if sync.remembers() && signin::keep_for(platform.as_ref(), &kept, before.as_deref()).is_err() {
                    let _ = signin::keep_for(platform.as_ref(), &kept, None);
                }
                if known.is_none() {
                    take_back(s, account, limits_before);
                }
                Ok(Err(why))
            })
            .await;
        match added {
            Ok(Ok(account)) => Ok(SignInOutcome::SignedIn { account, email: address, name }),
            Ok(Err(reason)) => Ok(SignInOutcome::Failed { reason }),
            Err(CoreError::Cancelled) => Err(CoreError::Cancelled),
            Err(CoreError::Failed { reason } | CoreError::BadRequest { reason }) => Ok(SignInOutcome::Failed { reason }),
            Err(_) => Ok(failed("the account could not be added")),
        }
    }
}

impl Core {
    /// Google has given a sign-in ([`Given`]).
    pub(crate) fn given(&self) -> Given {
        Given(Some(self.sink()))
    }

    /// The endpoints of Google's sign-in: mail, and who signs in.
    pub(crate) fn google_endpoints(&self, oauth: &OAuth) -> Endpoints {
        self.signins.at(Endpoints::of(oauth))
    }

    /// [`Core::remove_account`] for a Google account: its sign-in and the account go from the phone
    /// first (the account stays while the store won't let go of the sign-in), then the sign-in is
    /// given back at Google.
    pub(crate) async fn remove_google(&self, account: u64) -> Result<(), CoreError> {
        let (platform, sync) = (self.native.clone(), self.sync.clone());
        let (grant, others) = self
            .call(move |s| {
                let gone = s.mailbox.account(account).cloned().ok_or(CoreError::Internal)?;
                let grant = sync.grant_of(s, &gone);
                if !let_go(s, platform.as_ref(), &gone) {
                    return Err(CoreError::Failed { reason: SIGN_IN_STAYS.to_string() });
                }
                s.run("account.remove", &json!({"id": account})).map_err(CoreError::from)?;
                sync.cancel_fetches(Some(account));
                sync.forget_account(s, account);
                let others = s.mailbox.accounts.iter().filter(|a| is_google(a)).map(|a| a.email.trim().to_string()).collect();
                Ok((grant, others))
            })
            .await?;
        match grant {
            Ok(Some(grant)) => self.give_back(grant, others),
            Ok(None) => {}
            // (It couldn't be read, so it can't be given back: the owner is told instead.)
            Err(()) => self.sink().push(Event::GoogleAccessRemains),
        }
        Ok(())
    }

    /// Give a removed account's sign-in back at Google (RFC 7009), on a thread of its own: the
    /// removal never waits for it, nor is undone by it. When Google doesn't confirm it, the app is
    /// told ([`Event::GoogleAccessRemains`]), so that the owner can take it back there. Giving one
    /// back ends every sign-in of that Google user with MailCraft, so it isn't done while one of the
    /// Google accounts still here (`others`) is the same user's, its address changed at Google
    /// ([`SignIns::shared_with`]).
    fn give_back(&self, refresh: String, others: Vec<String>) {
        let (signins, sink) = (self.signins.clone(), self.sink());
        let refused = sink.clone();
        let job = move || {
            let give = || match signins.shared_with(&refresh, &others) {
                Some(true) => true,
                Some(false) => signins.revoke(&refresh),
                None => false,
            };
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(give)).unwrap_or(false);
            if !done {
                sink.push(Event::GoogleAccessRemains);
            }
        };
        if std::thread::Builder::new().name("mailcraft-revoke".to_string()).spawn(job).is_err() {
            refused.push(Event::GoogleAccessRemains);
        }
    }
}
