// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Sign in with Google on the phone, through a fake platform, a page of our own and a token endpoint
//! on this machine: Google is never asked anything, and every name is invented.

use std::sync::atomic::Ordering;

use mailcraft_charset::base64::URL_SAFE_NO_PAD;
use mailcraft_model::{AccountKind, OAuthProvider, Security};

use crate::accounts_tests::{Rig, SCHEME, TokenServer, query_of};
use crate::fake_tests::block_on;
use crate::{CoreError, Event, SignInOutcome};

const CLIENT: &str = "0000-placeholder.apps.googleusercontent.com";
const ADA: &str = "ada@gmail.example";
const KEY: &str = "refresh:ada@gmail.example|imap=imap.gmail.com:993|smtp=smtp.gmail.com:465";
const BACK: &str = "?state={state}&iss=https://accounts.google.com&code=the-code&scope=email&authuser=0&prompt=consent";

fn answer(email: &str, scope: &str, refresh: &str) -> String {
    let claims =
        format!(r#"{{"iss":"https://accounts.google.com","aud":"{CLIENT}","azp":"{CLIENT}","iat":1000,"exp":4102444800,"email":"{email}"}}"#);
    let id_token = format!("e30.{}.sig", URL_SAFE_NO_PAD.encode(claims.as_bytes()));
    format!(
        r#"{{"token_type":"Bearer","expires_in":3599,"access_token":"the-access-token","refresh_token":"{refresh}","scope":"{scope}","id_token":"{id_token}"}}"#
    )
}

fn server_for(email: &'static str) -> TokenServer {
    TokenServer::start(move |_| (200, answer(email, "https://mail.google.com/ openid email", "refresh-1")))
}

fn rig(server: &TokenServer) -> Rig {
    let rig = Rig::new(server);
    *rig.core.signins.google_id.lock().unwrap() = Some(CLIENT.to_string());
    comes_back_with(&rig, BACK);
    rig
}

/// Google's page comes back to the address with one slash, as it is registered there.
fn comes_back_with(rig: &Rig, tail: &'static str) {
    *rig.phone.on_page.lock().unwrap() = Box::new(move |core, asked| {
        core.hand_back_redirect(format!("{SCHEME}:/oauth2redirect{}", tail.replace("{state}", &asked["state"])));
    });
}

fn sign_in(rig: &Rig, hint: &str) -> SignInOutcome {
    block_on(rig.core.sign_in_google(hint.to_string(), Default::default())).unwrap()
}

fn signed_in(rig: &Rig) -> u64 {
    match sign_in(rig, "") {
        SignInOutcome::SignedIn { account, .. } => account,
        other => panic!("{other:?}"),
    }
}

fn accounts(rig: &Rig) -> Vec<mailcraft_model::Account> {
    let all = block_on(rig.core.call(|s| Ok(s.mailbox.accounts.clone()))).unwrap();
    all.into_iter().filter(|a| a.oauth.is_some()).collect()
}

/// The next event of the kinds asked for here, passing over the rest.
fn told_access_remains(rig: &Rig) -> bool {
    for _ in 0..200 {
        match block_on(rig.core.next_event()) {
            Some(Event::GoogleAccessRemains) => return true,
            Some(_) => {}
            None => return false,
        }
    }
    false
}

fn wait_revoked(rig: &Rig) -> Vec<String> {
    for _ in 0..200 {
        let asked = rig.core.signins.revoked.lock().unwrap().clone();
        if !asked.is_empty() {
            return asked;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    Vec::new()
}

#[test]
fn a_build_without_a_client_offers_no_google_and_opens_no_page() {
    let server = server_for(ADA);
    let rig = Rig::new(&server);
    // (Whatever id the tests themselves were built with is not this build's to use.)
    *rig.core.signins.google_id.lock().unwrap() = Some(String::new());
    assert!(!rig.core.google_sign_in_offered());
    assert!(matches!(sign_in(&rig, ""), SignInOutcome::Failed { .. }));
    assert!(rig.phone.pages.lock().unwrap().is_empty() && accounts(&rig).is_empty());
}

#[test]
fn a_google_account_is_added_for_the_address_that_signed_in_with_its_refresh_token_alone() {
    let server = server_for(ADA);
    let rig = rig(&server);
    assert!(rig.core.google_sign_in_offered());
    // (What was typed is a hint: the account is the one Google names.)
    let outcome = sign_in(&rig, "someone.else@gmail.example");
    let SignInOutcome::SignedIn { account, email, .. } = outcome.clone() else { panic!("{outcome:?}") };
    assert_eq!(email, ADA);
    let all = accounts(&rig);
    let a = &all[0];
    assert_eq!((all.len(), a.id, a.email.as_str(), a.kind), (1, account, ADA, AccountKind::Imap));
    let (incoming, outgoing) = (a.incoming.as_ref().unwrap(), a.outgoing.as_ref().unwrap());
    assert_eq!((incoming.host.as_str(), incoming.port, incoming.security), ("imap.gmail.com", 993, Security::Tls));
    assert_eq!((outgoing.host.as_str(), outgoing.port, outgoing.security), ("smtp.gmail.com", 465, Security::Tls));
    // No client's id is written into the mailbox.
    let oauth = a.oauth.as_ref().unwrap();
    assert_eq!((oauth.provider, oauth.client_id.as_str()), (OAuthProvider::Google, ""));
    assert_eq!(block_on(rig.core.keep_offline(account)).unwrap(), "1m");
    assert_eq!((rig.secret(KEY).as_deref(), rig.secrets_kept()), (Some("refresh-1"), 1));
    assert!(!rig.phone.secrets.kept.lock().unwrap().iter().any(|(_, v)| v.contains("the-access-token")));
    assert!(!format!("{outcome:?}").contains("refresh-1"));
    // Mail is all that is asked for, with the phone's client, and no secret is sent.
    let page = query_of(&rig.phone.pages.lock().unwrap()[0]);
    assert_eq!((page["scope"].as_str(), page["client_id"].as_str()), ("https://mail.google.com/ openid email", CLIENT));
    assert_eq!(page["redirect_uri"], format!("{SCHEME}:/oauth2redirect"));
    assert!(!server.forms.lock().unwrap()[0].contains("client_secret"));
}

#[test]
fn a_no_a_missing_mail_box_and_a_foreign_answer_leave_nothing() {
    let server = TokenServer::start(|_| (200, answer(ADA, "openid https://www.googleapis.com/auth/userinfo.email", "refresh-1")));
    let rig = rig(&server);
    assert_eq!(sign_in(&rig, ""), SignInOutcome::MailNotAllowed);
    comes_back_with(&rig, "?error=access_denied&state={state}");
    assert_eq!(sign_in(&rig, ""), SignInOutcome::Declined);
    for tail in ["?code=c&state=old", "?code=c&state={state}&code=d", "?code=c&state={state}&iss=https://evil.example"] {
        comes_back_with(&rig, tail);
        assert!(matches!(sign_in(&rig, ""), SignInOutcome::Failed { .. }), "{tail}");
    }
    rig.phone.opens.store(false, Ordering::Relaxed);
    assert_eq!(sign_in(&rig, ""), SignInOutcome::NoBrowser);
    assert_eq!((server.asked(), rig.secrets_kept(), accounts(&rig).len()), (1, 0, 0));
}

#[test]
fn a_store_or_a_send_receive_that_refuses_leaves_no_account_and_no_sign_in() {
    let server = server_for(ADA);
    let rig = rig(&server);
    rig.phone.secrets.refuse.store(true, Ordering::Relaxed);
    assert!(matches!(sign_in(&rig, ""), SignInOutcome::Failed { .. }));
    rig.phone.secrets.refuse.store(false, Ordering::Relaxed);
    rig.core.sync.refuse_adopt.store(true, Ordering::Relaxed);
    assert!(matches!(sign_in(&rig, ""), SignInOutcome::Failed { .. }));
    assert_eq!((rig.secrets_kept(), accounts(&rig).len()), (0, 0));
    // An account the owner had keeps the sign-in it had.
    rig.core.sync.refuse_adopt.store(false, Ordering::Relaxed);
    signed_in(&rig);
    *rig.phone.secrets.kept.lock().unwrap() = vec![(KEY.into(), "older".into())];
    rig.core.sync.refuse_adopt.store(true, Ordering::Relaxed);
    assert!(matches!(sign_in(&rig, ""), SignInOutcome::Failed { .. }));
    assert_eq!((rig.secret(KEY).as_deref(), accounts(&rig).len()), (Some("older"), 1));
}

#[test]
fn signing_in_again_takes_the_same_address_only() {
    let who = std::sync::Arc::new(std::sync::Mutex::new(ADA));
    let named = who.clone();
    let server = TokenServer::start(move |_| (200, answer(*named.lock().unwrap(), "https://mail.google.com/ openid email", "refresh-new")));
    let rig = rig(&server);
    let account = signed_in(&rig);
    *rig.phone.secrets.kept.lock().unwrap() = vec![(KEY.into(), "kept".into())];
    *who.lock().unwrap() = "bo@gmail.example";
    assert!(matches!(block_on(rig.core.sign_in(account)), Err(CoreError::Failed { .. })));
    assert_eq!((rig.secret(KEY).as_deref(), rig.secrets_kept(), accounts(&rig).len()), (Some("kept"), 1, 1));
    // The page was told whose sign-in it is.
    assert_eq!(query_of(rig.phone.pages.lock().unwrap().last().unwrap())["login_hint"], ADA);
    *who.lock().unwrap() = ADA;
    block_on(rig.core.sign_in(account)).unwrap();
    assert_eq!(rig.secret(KEY).as_deref(), Some("refresh-new"));
}

#[test]
fn removing_the_account_takes_its_sign_in_and_gives_it_back_at_google() {
    let server = server_for(ADA);
    let rig = rig(&server);
    let account = signed_in(&rig);
    block_on(rig.core.remove_account(account)).unwrap();
    assert!(accounts(&rig).is_empty() && rig.secret(KEY).is_none());
    assert_eq!(wait_revoked(&rig), ["refresh-1"]);
}

#[test]
fn a_removal_google_does_not_confirm_stands_and_the_owner_is_told() {
    let server = server_for(ADA);
    let rig = rig(&server);
    let account = signed_in(&rig);
    rig.core.signins.revoking_fails.store(true, Ordering::Relaxed);
    block_on(rig.core.remove_account(account)).unwrap();
    assert!(accounts(&rig).is_empty() && rig.secret(KEY).is_none());
    assert!(told_access_remains(&rig));
}
