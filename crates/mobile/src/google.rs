// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Google accounts on the phone: Sign in with Google, signing in again, and Remove Account with the
//! sign-in given back at Google. The page, the redirect and the tokens are the host's
//! (`mailcraft_host::signin`); an account is in with its sign-in, or neither is.
//!
//! The account is an IMAP one at Gmail's servers, as the desktop makes it. Only mail is asked for:
//! the phone keeps no Google calendar or contacts in step yet.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use mailcraft_engine::Session;
use mailcraft_engine::sync_driver::signed_in_as_other;
use mailcraft_host::signin::{self, Endpoints};
use mailcraft_i18n::Lang;
use mailcraft_model::sync::Tokens;
use mailcraft_model::{Account, OAuth, OAuthProvider, Server};
use serde_json::json;

use crate::accounts::{SignInOutcome, SignIns, Signed, add_new, let_go, take_back};
use crate::events::EventSink;
use crate::keep::Keep;
use crate::limits::DownloadSettings;
use crate::platform::Native;
use crate::sync::SyncHost;
use crate::sync_api::adopt_refusal;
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

/// What is still to be said of access that may stand at Google with nothing here using it. It is noted in
/// the mailbox's folder too ([`Keep::note_access`]: that it may, never whose), from before a sign-in is let
/// go of until the owner has read it: the app may be closed before Google answers, or before it is read.
pub(crate) struct Access {
    sink: EventSink,
    keep: Option<Arc<Keep>>,
    open: Mutex<Open>,
    /// Told when a [`Given`] is settled.
    settled: Condvar,
}

#[derive(Default)]
struct Open {
    /// The sign-ins Google gave of which it isn't known yet what becomes of them ([`Given`]).
    given: usize,
    /// The owner has still to read that access may stand.
    stands: bool,
}

impl Open {
    fn noted(&self) -> bool {
        self.stands || self.given > 0
    }
}

impl Access {
    /// As `keep` has it from an earlier run of the app, which is then told again.
    pub(crate) fn open(sink: EventSink, keep: Option<Arc<Keep>>) -> Arc<Access> {
        let stands = keep.as_ref().is_some_and(|k| k.access_noted());
        if stands {
            sink.push(Event::GoogleAccessRemains);
        }
        Arc::new(Access { sink, keep, open: Mutex::new(Open { given: 0, stands }), settled: Condvar::new() })
    }

    fn change(&self, f: impl FnOnce(&mut Open)) {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        let before = open.noted();
        f(&mut open);
        // (While it stands it is written again at every change: a full disk may have refused it before.)
        if (open.noted() || before)
            && let Some(keep) = &self.keep
        {
            keep.note_access(open.noted());
        }
    }

    /// Google has given a sign-in, or one is about to be let go of here.
    pub(crate) fn given(self: &Arc<Access>) -> Given {
        self.change(|open| open.given = open.given.saturating_add(1));
        Given(Some(self.clone()))
    }

    /// Wait until no sign-in is being given back, or until `cancel`.
    pub(crate) fn wait(&self, cancel: &AtomicBool) {
        let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        while open.given > 0 && !cancel.load(Ordering::Acquire) {
            open = self.settled.wait_timeout(open, Duration::from_millis(100)).unwrap_or_else(PoisonError::into_inner).0;
        }
    }
}

/// A sign-in that stands at Google, of which it isn't settled yet that an account here has it or that
/// Google ended it. Dropped before (refused, called off, somebody else's, not confirmed), the app is told
/// that it stands there: one that was never an account's isn't given back, as that would end the owner's
/// sign-ins on other devices too.
pub(crate) struct Given(Option<Arc<Access>>);

impl Given {
    /// Nothing of Google's.
    pub(crate) fn none() -> Given {
        Given(None)
    }

    pub(crate) fn settled(mut self) {
        self.end(false);
    }

    fn end(&mut self, stands: bool) {
        let Some(access) = self.0.take() else { return };
        access.change(|open| {
            open.given = open.given.saturating_sub(1);
            open.stands |= stands;
        });
        access.settled.notify_all();
        if stands {
            access.sink.push(Event::GoogleAccessRemains);
        }
    }
}

impl Drop for Given {
    fn drop(&mut self) {
        self.end(true);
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
            drop(self.revoke_gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner));
            let mut asked = self.revoked.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            asked.push(refresh.to_string());
            !self.revoking_fails.load(std::sync::atomic::Ordering::Relaxed)
        }
        #[cfg(not(test))]
        signin::revoke_google(refresh).is_ok()
    }
}

/// Keep `tokens` as the sign-in of `account`, in the phone's store (when the owner lets it be) and for the
/// session, or in neither: why not, with what the store had before put back.
pub(crate) fn keep_sign_in(s: &mut Session, platform: &Native, sync: &SyncHost, lang: Lang, account: u64, tokens: Tokens) -> Result<(), String> {
    // (Somebody else's is never written, not even for a moment: `adopt` refuses it.)
    let own = s.mailbox.account(account).filter(|a| sync.remembers() && !signed_in_as_other(a, &tokens)).cloned();
    let Some(a) = own else {
        return adopt_refusal(lang, sync.adopt(s, account, tokens)).map_or(Ok(()), Err);
    };
    let before = signin::kept_for(platform, &a);
    let (before, why) = match signin::keep_for(platform, &a, &tokens.refresh) {
        Err(why) => (before, why.to_string()),
        Ok(()) => match adopt_refusal(lang, sync.adopt(s, account, tokens)) {
            // (It was written over: one that couldn't be read is gone, and the refused one must go.)
            Some(why) => (Ok(before.unwrap_or_default()), why),
            None => return Ok(()),
        },
    };
    signin::put_back_for(platform, &a, before);
    Err(why)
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
        let Signed { address, tokens, place, given } = match self.provider_sign_in(OAuthProvider::Google, signin::hint_of(&email)).await? {
            Ok(signed) => signed,
            Err(outcome) => return Ok(outcome),
        };
        let name = tokens.name.clone();
        let (for_call, called) = (address.clone(), name.clone());
        let (platform, sync, lang) = (self.native.clone(), self.sync.clone(), self.lang());
        // One job on the session's thread: the account and its sign-in, or neither.
        let added = self
            .call_for(place, given, address.clone(), move |s| {
                let known = s.mailbox.accounts.iter().find(|a| is_google(a) && a.email.trim().eq_ignore_ascii_case(&for_call)).map(|a| a.id);
                let limits_before = s.mailbox.device_limits;
                let account = match known {
                    Some(id) => id,
                    None => add_new(s, &new_account(&for_call, &called), settings)?,
                };
                if let Err(why) = keep_sign_in(s, platform.as_ref(), &sync, lang, account, tokens) {
                    if known.is_none() {
                        take_back(s, account, limits_before);
                    }
                    return Ok(Err(why));
                }
                Ok(Ok(account))
            })
            .await;
        self.added(added, address, name)
    }

    /// The owner has read that Google may still give MailCraft access ([`Event::GoogleAccessRemains`]).
    /// Until this is called every start of the app says it again.
    pub fn google_access_notice_shown(&self) {
        self.access.change(|open| open.stands = false);
    }
}

impl Core {
    /// The endpoints of Google's sign-in: mail, and who signs in.
    pub(crate) fn google_endpoints(&self, oauth: &OAuth) -> Endpoints {
        self.signins.at(Endpoints::of(oauth))
    }

    /// [`Core::remove_account`] for a Google account: its sign-in and the account go from the phone
    /// first (the account stays while the store won't let go of the sign-in), then the sign-in is
    /// given back at Google. That it may stand there is on disk before it goes ([`Access`]).
    pub(crate) async fn remove_google(&self, account: u64) -> Result<(), CoreError> {
        let (platform, sync, access) = (self.native.clone(), self.sync.clone(), self.access.clone());
        let (grant, others, given) = self
            .call(move |s| {
                let gone = s.mailbox.account(account).cloned().ok_or(CoreError::Internal)?;
                let grant = sync.grant_of(s, &gone);
                let given = access.given();
                if !let_go(s, platform.as_ref(), &gone) {
                    given.settled();
                    return Err(CoreError::Failed { reason: SIGN_IN_STAYS.to_string() });
                }
                s.run("account.remove", &json!({"id": account})).map_err(CoreError::from)?;
                sync.cancel_fetches(Some(account));
                sync.forget_account(s, account);
                let others = s.mailbox.accounts.iter().filter(|a| is_google(a)).map(|a| a.email.trim().to_string()).collect();
                Ok((grant, others, given))
            })
            .await?;
        match grant {
            Ok(Some(grant)) => self.give_back(grant, others, given),
            Ok(None) => given.settled(),
            // (It couldn't be read, so it can't be given back: the owner is told instead.)
            Err(()) => drop(given),
        }
        Ok(())
    }

    /// Give a removed account's sign-in back at Google (RFC 7009), on a thread of its own: the
    /// removal never waits for it, nor is undone by it. When Google doesn't confirm it, the app is
    /// told ([`Event::GoogleAccessRemains`]), so that the owner can take it back there. Giving one
    /// back ends every sign-in of that Google user with MailCraft, so it isn't done while one of the
    /// Google accounts still here (`others`) is the same user's, its address changed at Google
    /// ([`SignIns::shared_with`]).
    fn give_back(&self, refresh: String, others: Vec<String>, given: Given) {
        let signins = self.signins.clone();
        let job = move || {
            let give = || match signins.shared_with(&refresh, &others) {
                Some(true) => true,
                Some(false) => signins.revoke(&refresh),
                None => false,
            };
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(give)).unwrap_or(false);
            if done {
                given.settled();
            }
        };
        // (One that can't be started drops `given`, which tells the owner.)
        let _ = std::thread::Builder::new().name("mailcraft-revoke".to_string()).spawn(job);
    }
}
