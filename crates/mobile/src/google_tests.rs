// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Sign in with Google on the phone, through a fake platform, a page of our own and a token endpoint
//! on this machine: Google is never asked anything, and every name is invented.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use mailcraft_charset::base64::URL_SAFE_NO_PAD;
use mailcraft_engine::Session;
use mailcraft_host::imap::{ImapJob, run_renewing, with_credential};
use mailcraft_host::signin::{Endpoints, renew_with};
use mailcraft_host::sync::SendReceive;
use mailcraft_model::{AccountKind, FolderKind, Mailbox, OAuth, OAuthProvider, Security, Server};
use mailcraft_net::graph::standin::allow_loopback_tokens;

use crate::accounts_tests::{Rig, SCHEME, TokenServer, called_off_while_waiting, query_of};
use crate::fake_tests::{FakePlatform, block_on, now};
use crate::fetch::{Answer, FetchDone, Work};
use crate::fetch_tests::until;
use crate::keep_tests::Dir;
use crate::mail_accounts_tests::{DAY, id_of, long, run, servers};
use crate::sync_tests::drain;
use crate::{Core, CoreError, Event, FetchFailure, SignInOutcome};

const CLIENT: &str = "0000-placeholder.apps.googleusercontent.com";
const ADA: &str = "ada@gmail.example";
const KEY: &str = "refresh:ada@gmail.example|imap=imap.gmail.com:993|smtp=smtp.gmail.com:465";
const BACK: &str = "?state={state}&iss=https://accounts.google.com&code=the-code&scope=email&authuser=0&prompt=consent";

fn answer(email: &str, scope: &str, refresh: &str) -> String {
    answer_for(CLIENT, email, scope, refresh)
}

fn answer_for(client: &str, email: &str, scope: &str, refresh: &str) -> String {
    let claims =
        format!(r#"{{"iss":"https://accounts.google.com","aud":"{client}","azp":"{client}","iat":1000,"exp":4102444800,"email":"{email}"}}"#);
    let id_token = format!("e30.{}.sig", URL_SAFE_NO_PAD.encode(claims.as_bytes()));
    format!(
        r#"{{"token_type":"Bearer","expires_in":3599,"access_token":"the-access-token","refresh_token":"{refresh}","scope":"{scope}","id_token":"{id_token}"}}"#
    )
}

fn server_for(email: &'static str) -> TokenServer {
    TokenServer::start(move |_| (200, answer(email, "https://mail.google.com/ openid email", "refresh-1")))
}

fn rig(server: &TokenServer) -> Rig {
    rig_in(server, None)
}

fn rig_in(server: &TokenServer, dir: Option<&str>) -> Rig {
    let rig = Rig::kept_in(server, dir);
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

fn wait_for(so: impl Fn() -> bool) {
    for _ in 0..500 {
        if so() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("it never came");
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

/// The core of a phone that has `mailbox`, its Google mail at the fake servers and its tokens at `google`.
fn phone_with(platform: &Arc<FakePlatform>, mailbox: Mailbox, google: &TokenServer) -> Arc<Core> {
    let at = format!("http://127.0.0.1:{}/token", google.port);
    let renew = move |oauth: &OAuth, refresh: &str| {
        renew_with(CLIENT, &Endpoints { authorize: at.clone(), token: at.clone(), ..Endpoints::of(oauth) }, oauth, refresh)
    };
    let fetching = renew.clone();
    let runner = SendReceive::with_runner(|_| panic!("Microsoft was asked")).with_imap_runner(move |job: ImapJob| {
        let _allowed = allow_loopback_tokens();
        run_renewing(job, &renew)
    });
    let make = move || {
        let mut s = Session::at(mailbox, now(), 0);
        s.prefs.sync_minutes = 0;
        s
    };
    let core = Core::start_with(platform.clone(), make, runner).unwrap();
    core.sync.set_fetch_runner(Arc::new(move |credential, work, cancel| {
        let _allowed = allow_loopback_tokens();
        let Work::Imap(request) = work else { panic!("Microsoft was asked") };
        let (answer, renewal) = with_credential(&request.account, credential, &fetching, |signed| {
            Answer::Messages(mailcraft_net::fetch_imap(&request, signed.secret(), &cancel))
        });
        FetchDone { answer, renewal }
    }));
    core
}

fn asks(events: &[Event]) -> usize {
    events.iter().filter(|e| matches!(e, Event::SignInNeeded { .. })).count()
}

/// The background worker sends and receives with a renewed token; once the owner has withdrawn the
/// sign-in at Google, it is asked for once, and neither a round, a download nor a new process shows
/// the dead one to Google again. The tokens are in no file and in nothing that is said.
#[test]
fn a_withdrawn_sign_in_is_asked_for_once_by_the_background_worker() {
    let withdrawn = Arc::new(AtomicBool::new(false));
    let gone = withdrawn.clone();
    let google = TokenServer::start(move |_| match gone.load(Ordering::Relaxed) {
        false => (200, answer("ada@example.org", "https://mail.google.com/ openid email", "refresh-1")),
        true => (400, r#"{"error":"invalid_grant","error_description":"Token has been expired or revoked."}"#.to_string()),
    });
    let (imap, smtp) = servers(vec![long(1, "Recent", now() - DAY)]);
    imap.world().token = "the-access-token".into();
    smtp.world().token = "the-access-token".into();
    let mut mailbox = Mailbox::with_local_account("Ada", "ada@example.org");
    let server = |port| Some(Server { host: "127.0.0.1".into(), port, security: Security::None });
    let a = &mut mailbox.accounts[0];
    (a.kind, a.username) = (AccountKind::Imap, "ada@example.org".into());
    (a.incoming, a.outgoing) = (server(imap.port), server(smtp.port));
    a.oauth = Some(OAuth { provider: OAuthProvider::Google, ..Default::default() });
    let (account, signed) = (a.id, a.clone());
    let platform = FakePlatform::new();
    platform.secrets.kept.lock().unwrap().push((mailcraft_host::secrets::secret_key("refresh", &signed), "refresh-1".into()));
    let core = phone_with(&platform, mailbox, &google);

    let send = |core: &Core| {
        run(core, "mail.new", serde_json::json!({"account": account, "to": "bob@example.org", "subject": "Hello", "body": "Hi"}));
        run(core, "compose.send", serde_json::json!({"confirmed": true}));
    };
    send(&core);
    let mut told = Vec::new();
    let first = block_on(core.background_sync(10_000)).unwrap();
    told.extend(drain(&core));
    assert!(first.finished && !first.sign_in_needed && first.errors.is_empty(), "{first:?}");
    assert_eq!(smtp.world().delivered.len(), 1);
    let recent = id_of(&core, "Recent");
    assert!(google.asked() >= 1 && asks(&told) == 0);

    // Withdrawn at Google while the app was closed: the worker starts it, and needs an access token.
    let mailbox = block_on(core.call(|s| Ok(s.mailbox.clone()))).unwrap();
    drop(core);
    let core = phone_with(&platform, mailbox, &google);
    withdrawn.store(true, Ordering::Relaxed);
    send(&core);
    let before = google.asked();
    let over = block_on(core.background_sync(10_000)).unwrap();
    told.extend(drain(&core));
    assert!(over.sign_in_needed, "{over:?}");
    assert_eq!((google.asked() - before, asks(&told)), (1, 1), "{told:?}");
    let kept = platform.secrets.kept.lock().unwrap().clone();
    assert!(!kept.iter().any(|(_, v)| v.contains("refresh-1")), "the dead sign-in is not kept");

    // More rounds and an opened message: nothing goes to Google. Each round says so at most once (the
    // app keeps one notice for it), and no page opens by itself.
    for _ in 0..3 {
        assert!(block_on(core.background_sync(5_000)).unwrap().sign_in_needed);
        let round = drain(&core);
        assert!(asks(&round) <= 1, "{round:?}");
        told.extend(round);
    }
    let _ = block_on(core.open_message(recent)).unwrap();
    told.extend(until(&core, |e| matches!(e, Event::FetchFailed { reason: FetchFailure::SignInNeeded, .. })));
    told.extend(drain(&core));
    assert_eq!(google.asked() - before, 1);
    assert!(platform.opened.lock().unwrap().is_empty());
    assert_eq!(smtp.world().delivered.len(), 1);
    let mailbox = block_on(core.call(|s| Ok(s.mailbox.clone()))).unwrap();
    let outbox = mailbox.folder_of_kind(account, FolderKind::Outbox).unwrap();
    assert_eq!(mailbox.messages.values().filter(|m| m.folder == outbox).count(), 1, "what was written waits for the sign-in");

    // Killed and started again: the status says who has to sign in, and still nothing is asked of Google.
    drop(core);
    let file = serde_json::to_string(&mailbox).unwrap();
    let later = phone_with(&platform, mailbox, &google);
    let status = block_on(later.sync_status()).unwrap();
    assert_eq!(status.needs_sign_in, [account]);
    let _ = block_on(later.background_sync(5_000));
    assert_eq!(google.asked() - before, 1);
    for secret in ["refresh-1", "the-access-token"] {
        assert!(!file.contains(secret) && !format!("{told:?}{first:?}{over:?}{status:?}").contains(secret), "{secret}");
    }
}

/// Google finds that the code's verifier isn't the one the page was shown the hash of (RFC 7636 §4.6), or
/// the owner calls the sign-in off: no account, and nothing kept.
#[test]
fn a_refused_verifier_and_a_sign_in_called_off_leave_nothing() {
    let server = TokenServer::start(|_| (400, r#"{"error":"invalid_grant","error_description":"Invalid code verifier."}"#.to_string()));
    let rig = rig(&server);
    assert!(matches!(sign_in(&rig, ""), SignInOutcome::Failed { .. }));
    assert_eq!(server.asked(), 1);
    *rig.phone.on_page.lock().unwrap() = Box::new(|core, _| core.cancel_sign_in());
    assert_eq!(sign_in(&rig, ""), SignInOutcome::Cancelled);
    assert_eq!((server.asked(), rig.secrets_kept(), accounts(&rig).len()), (1, 0, 0));
}

/// Whether a kept sign-in survives a renewal that Google answers with `body`.
fn survives(status: u16, body: &'static str) -> bool {
    let google = TokenServer::start(move |_| (status, body.to_string()));
    let (imap, smtp) = servers(vec![]);
    let mut mailbox = Mailbox::with_local_account("Ada", "ada@example.org");
    let server = |port| Some(Server { host: "127.0.0.1".into(), port, security: Security::None });
    let a = &mut mailbox.accounts[0];
    (a.kind, a.username) = (AccountKind::Imap, "ada@example.org".into());
    (a.incoming, a.outgoing) = (server(imap.port), server(smtp.port));
    a.oauth = Some(OAuth { provider: OAuthProvider::Google, ..Default::default() });
    let key = mailcraft_host::secrets::secret_key("refresh", a);
    let platform = FakePlatform::new();
    platform.secrets.kept.lock().unwrap().push((key.clone(), "refresh-1".into()));
    let core = phone_with(&platform, mailbox, &google);
    let _ = block_on(core.background_sync(10_000));
    assert!(google.asked() >= 1);
    platform.secrets.kept.lock().unwrap().iter().any(|(k, _)| *k == key)
}

#[test]
fn only_invalid_grant_deletes_a_kept_sign_in() {
    assert!(!survives(400, r#"{"error":"invalid_grant"}"#));
    let mut lost = Vec::new();
    for body in [
        r#"{"error":"invalid_client"}"#,
        r#"{"error":"unauthorized_client"}"#,
        r#"{"error":"access_denied"}"#,
        r#"{"error":"temporarily_unavailable"}"#,
        r#"{"error":"invalid_request"}"#,
        r#"{"error":"admin_policy_enforced"}"#,
        r#"{"error":"invalid_scope"}"#,
        r#"{"error":"interaction_required"}"#,
        r#"{"error":"consent_required"}"#,
        "<html>Sign in to the hotel's Wi-Fi</html>",
        "{}",
    ] {
        if !survives(400, body) {
            lost.push(body);
        }
    }
    assert!(lost.is_empty(), "deleted for: {lost:?}");
    // Nor do tokens that lack the mail.
    assert!(survives(200, r#"{"token_type":"Bearer","expires_in":3599,"access_token":"a","scope":"openid email"}"#));
}

#[test]
fn a_removal_that_could_not_read_the_store_says_the_access_remains() {
    let server = server_for(ADA);
    let rig = rig(&server);
    let account = signed_in(&rig);
    // A new process: nothing of the sign-in is in memory, and the key store can't be read just now.
    block_on(rig.core.call({
        let sync = rig.core.sync.clone();
        move |s| {
            sync.forget_account(s, account);
            Ok(())
        }
    }))
    .unwrap();
    rig.phone.secrets.unreadable.store(true, Ordering::Relaxed);
    block_on(rig.core.remove_account(account)).unwrap();
    assert!(remains(&rig) && accounts(&rig).is_empty() && rig.secret(KEY).is_none());
    assert!(rig.core.signins.revoked.lock().unwrap().is_empty());
}

#[test]
fn a_finished_sign_in_that_is_dropped_is_said_to_stand_at_google() {
    let server = server_for(ADA);
    let rig = rig(&server);
    // The address is there already, with an app password.
    block_on(rig.core.call(|s| {
        s.run("account.add", &serde_json::json!({"email": ADA, "name": "Ada", "incoming": {"host": "imap.gmail.com"}})).map_err(CoreError::from)
    }))
    .unwrap();
    let outcome = sign_in(&rig, "");
    assert!(matches!(outcome, SignInOutcome::Failed { .. }), "{outcome:?}");
    assert_eq!(rig.secrets_kept(), 0);
    // Told, and not given back: that would end the owner's sign-in on other devices too.
    assert!(remains(&rig));
    assert!(rig.core.signins.revoked.lock().unwrap().is_empty());

    // Somebody else's, mail not allowed, and called off while Google was giving it, likewise.
    let who = Arc::new(std::sync::Mutex::new((ADA, "https://mail.google.com/ openid email")));
    let (named, calls_off) = (who.clone(), Arc::new(AtomicBool::new(false)));
    let (off, slot) = (calls_off.clone(), Arc::new(std::sync::Mutex::new(None::<Arc<Core>>)));
    let core = slot.clone();
    let server = TokenServer::start(move |_| {
        if off.load(Ordering::Relaxed) {
            core.lock().unwrap().as_ref().unwrap().cancel_sign_in();
        }
        let (email, scope) = *named.lock().unwrap();
        (200, answer(email, scope, "refresh-1"))
    });
    let rig = self::rig(&server);
    *slot.lock().unwrap() = Some(rig.core.clone());
    let account = signed_in(&rig);
    assert!(!remains(&rig), "one that is kept says nothing");
    who.lock().unwrap().0 = "bo@gmail.example";
    let Err(CoreError::Failed { reason }) = block_on(rig.core.sign_in(account)) else { panic!("taken") };
    assert!(reason.contains("remove this account and add it again") && remains(&rig), "{reason}");
    *who.lock().unwrap() = (ADA, "openid email");
    assert_eq!(sign_in(&rig, ""), SignInOutcome::MailNotAllowed);
    assert!(remains(&rig));
    *who.lock().unwrap() = (ADA, "https://mail.google.com/ openid email");
    calls_off.store(true, Ordering::Relaxed);
    assert_eq!(sign_in(&rig, ""), SignInOutcome::Cancelled);
    assert!(!remains(&rig), "the account here goes on with the sign-in it had");
    who.lock().unwrap().0 = "bo@gmail.example";
    assert_eq!(sign_in(&rig, ""), SignInOutcome::Cancelled);
    assert!(remains(&rig) && rig.core.signins.revoked.lock().unwrap().is_empty());
    slot.lock().unwrap().take();
}

/// Whether the app was told, since it was last asked, that access may stand at Google.
fn remains(rig: &Rig) -> bool {
    drain(&rig.core).iter().any(|e| matches!(e, Event::GoogleAccessRemains))
}

#[test]
fn removing_the_phones_data_says_the_access_remains() {
    let server = server_for(ADA);
    let rig = rig(&server);
    signed_in(&rig);
    let gone = block_on(rig.core.delete_local_data());
    assert!(gone.is_ok() && rig.secret(KEY).is_none());
    assert!(remains(&rig) && rig.core.signins.revoked.lock().unwrap().is_empty());
}

#[test]
fn a_store_that_keeps_the_sign_in_keeps_the_account_until_it_lets_go() {
    let server = server_for(ADA);
    let rig = rig(&server);
    let account = signed_in(&rig);
    rig.phone.secrets.stuck.store(true, Ordering::Relaxed);
    assert!(matches!(block_on(rig.core.remove_account(account)), Err(CoreError::Failed { .. })));
    assert_eq!(accounts(&rig).len(), 1);
    assert!(rig.core.signins.revoked.lock().unwrap().is_empty());
    rig.phone.secrets.stuck.store(false, Ordering::Relaxed);
    block_on(rig.core.remove_account(account)).unwrap();
    assert!(accounts(&rig).is_empty() && rig.secret(KEY).is_none());
    assert_eq!(wait_revoked(&rig), ["refresh-1"]);
}

#[test]
fn a_sign_in_that_does_not_say_whose_it_is_is_said_to_stand_at_google() {
    for body in
        [r#"{"token_type":"Bearer","access_token":"a","refresh_token":"r"}"#.to_string(), answer_for("another", ADA, "https://mail.google.com/", "r")]
    {
        let server = TokenServer::start(move |_| (200, body.clone()));
        let rig = rig(&server);
        assert!(matches!(sign_in(&rig, ""), SignInOutcome::Failed { .. }));
        assert!(remains(&rig) && rig.secrets_kept() == 0);
    }
    // (With no sign-in given there is nothing to say.)
    let server = TokenServer::start(|_| (400, r#"{"error":"invalid_request"}"#.into()));
    let rig = rig(&server);
    assert!(matches!(sign_in(&rig, ""), SignInOutcome::Failed { .. }));
    assert!(!remains(&rig));
}

/// Giving a sign-in back ends the Google user's every sign-in with MailCraft: not while another
/// account here is the same user's, added after the address was changed at Google.
#[test]
fn removing_a_renamed_account_leaves_the_one_added_in_its_place_signed_in() {
    let says = Arc::new(std::sync::Mutex::new((200, ADA, "refresh-old")));
    let now = says.clone();
    let server = TokenServer::start(move |_| {
        let (status, email, refresh) = *now.lock().unwrap();
        (status, answer(email, "https://mail.google.com/ openid email", refresh))
    });
    let rig = rig(&server);
    let add = |email, refresh| {
        *says.lock().unwrap() = (200, email, refresh);
        signed_in(&rig)
    };
    let old = add(ADA, "refresh-old");
    let bo = add("bo@gmail.example", "refresh-bo");
    let new = add("ada.new@gmail.example", "refresh-new");
    let settled = |asked: usize| wait_for(|| server.asked() > asked);

    // Its token names the new address, which is here.
    let asked = server.asked();
    block_on(rig.core.remove_account(old)).unwrap();
    settled(asked);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(rig.core.signins.revoked.lock().unwrap().is_empty() && !remains(&rig));

    // Somebody else's is given back though other accounts are here.
    *says.lock().unwrap() = (200, "bo@gmail.example", "refresh-bo");
    block_on(rig.core.remove_account(bo)).unwrap();
    assert_eq!(wait_revoked(&rig), ["refresh-bo"]);

    // One Google doesn't name just now stands, and the owner is told.
    let cy = {
        *says.lock().unwrap() = (200, "cy@gmail.example", "refresh-cy");
        signed_in(&rig)
    };
    says.lock().unwrap().0 = 500;
    drain(&rig.core);
    block_on(rig.core.remove_account(cy)).unwrap();
    assert!(told_access_remains(&rig));
    assert_eq!(wait_revoked(&rig), ["refresh-bo"]);

    // The last one needs no asking.
    let asked = server.asked();
    block_on(rig.core.remove_account(new)).unwrap();
    wait_for(|| rig.core.signins.revoked.lock().unwrap().len() == 2);
    assert_eq!((rig.core.signins.revoked.lock().unwrap()[1].as_str(), server.asked()), ("refresh-new", asked));
}

/// A phone whose one account is a Workspace address an administrator renamed: Google names the new one
/// at every renewal.
fn renamed_phone(google: &TokenServer) -> (Arc<FakePlatform>, Arc<Core>, impl Sized) {
    let (imap, smtp) = servers(vec![]);
    let mut mailbox = Mailbox::with_local_account("Ada", "ada@example.org");
    let server = |port| Some(Server { host: "127.0.0.1".into(), port, security: Security::None });
    let a = &mut mailbox.accounts[0];
    (a.kind, a.username) = (AccountKind::Imap, "ada@example.org".into());
    (a.incoming, a.outgoing) = (server(imap.port), server(smtp.port));
    a.oauth = Some(OAuth { provider: OAuthProvider::Google, ..Default::default() });
    let key = mailcraft_host::secrets::secret_key("refresh", a);
    let platform = FakePlatform::new();
    platform.secrets.kept.lock().unwrap().push((key, "refresh-1".into()));
    let core = phone_with(&platform, mailbox, google);
    (platform, core, (imap, smtp))
}

#[test]
fn a_renamed_address_is_not_shown_to_google_again_every_round() {
    let google = TokenServer::start(|_| (200, answer("ada.new@example.org", "https://mail.google.com/ openid email", "refresh-1")));
    let (platform, core, _servers) = renamed_phone(&google);
    let mut told = 0;
    for _ in 0..4 {
        assert!(block_on(core.background_sync(5_000)).unwrap().sign_in_needed);
        told += asks(&drain(&core));
    }
    assert_eq!((google.asked(), told), (1, 1));

    // It is said to be the address, in a later process too, and the removal still gives the sign-in back.
    let mailbox = block_on(core.call(|s| Ok(s.mailbox.clone()))).unwrap();
    let account = mailbox.accounts[0].id;
    assert_eq!(block_on(core.sync_status()).unwrap().renamed, [account]);
    drop(core);
    let later = phone_with(&platform, mailbox, &google);
    let status = block_on(later.sync_status()).unwrap();
    assert_eq!((status.needs_sign_in, status.renamed), (vec![account], vec![account]));
    let _ = block_on(later.background_sync(5_000));
    assert_eq!(google.asked(), 1);
    block_on(later.remove_account(account)).unwrap();
    for _ in 0..200 {
        if !later.signins.revoked.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(*later.signins.revoked.lock().unwrap(), ["refresh-1"]);
    assert!(!platform.secrets.kept.lock().unwrap().iter().any(|(_, v)| v == "refresh-1"));
}

#[test]
fn a_renamed_address_whose_sign_in_cannot_be_set_aside_stays_where_it_was() {
    let google = TokenServer::start(|_| (200, answer("ada.new@example.org", "https://mail.google.com/ openid email", "refresh-1")));
    let (platform, core, _servers) = renamed_phone(&google);
    platform.secrets.refuse.store(true, Ordering::Relaxed);
    for _ in 0..3 {
        assert!(block_on(core.background_sync(5_000)).unwrap().sign_in_needed);
    }
    assert_eq!(google.asked(), 1);
    platform.secrets.refuse.store(false, Ordering::Relaxed);
    // A later process finds the change again, and can still give the sign-in back.
    let mailbox = block_on(core.call(|s| Ok(s.mailbox.clone()))).unwrap();
    let account = mailbox.accounts[0].id;
    drop(core);
    let later = phone_with(&platform, mailbox, &google);
    assert!(block_on(later.background_sync(5_000)).unwrap().sign_in_needed);
    assert_eq!((google.asked(), block_on(later.sync_status()).unwrap().renamed), (2, vec![account]));
}

/// The owner removes everything on the phone while Google's page is open: the sign-in is called off, and its
/// page coming back afterwards adds no account to the phone just emptied.
#[test]
fn removing_the_phones_data_calls_off_a_sign_in_under_way() {
    let server = server_for(ADA);
    let rig = rig(&server);
    *rig.phone.on_page.lock().unwrap() = Box::new(|core, page| {
        block_on(core.delete_local_data()).unwrap();
        core.hand_back_redirect(format!("{SCHEME}:/oauth2redirect{}", BACK.replace("{state}", &page["state"])));
    });
    assert_eq!(sign_in(&rig, ""), SignInOutcome::Cancelled);
    assert_eq!((server.asked(), rig.secrets_kept(), accounts(&rig).len()), (0, 0, 0));
}

/// Called off when Google's answer is here and nobody has looked at it yet: it is dropped, and the owner is
/// told that the access stands at Google.
#[test]
fn a_sign_in_called_off_with_the_answer_waiting_adds_nothing() {
    struct Woken(AtomicBool);
    impl std::task::Wake for Woken {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::Release);
        }
    }
    let server = server_for(ADA);
    let rig = rig(&server);
    let mut signing_in = std::pin::pin!(rig.core.sign_in_google(String::new(), Default::default()));
    let woken = Arc::new(Woken(AtomicBool::new(false)));
    let waker = std::task::Waker::from(woken.clone());
    assert!(signing_in.as_mut().poll(&mut std::task::Context::from_waker(&waker)).is_pending());
    wait_for(|| woken.0.load(Ordering::Acquire));
    assert_eq!(server.asked(), 1);
    rig.core.cancel_sign_in();
    assert_eq!(block_on(signing_in).unwrap(), SignInOutcome::Cancelled);
    assert!(remains(&rig));
    assert_eq!((rig.secrets_kept(), accounts(&rig).len()), (0, 0));
}

/// Cancel while the account (or the one signing in again) waits behind something the session is busy with:
/// nothing is added, nothing is kept, and the owner is told that the access stands at Google.
#[test]
fn a_sign_in_called_off_while_it_waits_to_be_kept_keeps_nothing() {
    let server = server_for(ADA);
    let rig = rig(&server);
    assert_eq!(called_off_while_waiting(&rig, &server, || sign_in(&rig, "")), SignInOutcome::Cancelled);
    assert_eq!((rig.secrets_kept(), accounts(&rig).len()), (0, 0));
    assert!(remains(&rig));

    let account = signed_in(&rig);
    *rig.phone.secrets.kept.lock().unwrap() = vec![(KEY.into(), "kept".into())];
    let again = called_off_while_waiting(&rig, &server, || block_on(rig.core.sign_in(account)));
    assert!(matches!(again, Err(CoreError::Cancelled)), "{again:?}");
    assert_eq!(rig.secret(KEY).as_deref(), Some("kept"));
    // (The account goes on with the sign-in it had: ending the access at Google would end that.)
    assert!(!remains(&rig));
}

#[test]
fn removing_the_phones_data_says_the_access_remains_though_it_has_to_be_tried_again() {
    let server = server_for(ADA);
    let rig = rig(&server);
    signed_in(&rig);
    rig.phone.secrets.stuck.store(true, Ordering::Relaxed);
    assert!(block_on(rig.core.delete_local_data()).is_err());
    assert!(remains(&rig));
}

/// The phone's mailbox folder holds the note that access may stand, and the note says nothing else.
fn noted(dir: &Dir) -> bool {
    match std::fs::read(std::path::Path::new(dir.path()).join("google-access")) {
        Ok(note) => {
            assert_eq!(note, b"1");
            true
        }
        Err(_) => false,
    }
}

#[test]
fn a_removal_the_app_was_closed_on_is_told_at_the_next_starts_until_it_is_read() {
    let server = server_for(ADA);
    let dir = Dir::new();
    let first = rig_in(&server, Some(dir.path()));
    let account = signed_in(&first);
    assert!(!noted(&dir), "a sign-in that is kept leaves no note");
    // Google hasn't answered yet when the app goes.
    let unanswered = first.core.signins.revoke_gate.lock().unwrap();
    block_on(first.core.remove_account(account)).unwrap();
    assert!(noted(&dir) && !remains(&first));
    block_on(first.core.save_now()).unwrap();
    for _ in 0..2 {
        let later = rig_in(&server, Some(dir.path()));
        assert!(remains(&later) && accounts(&later).is_empty());
    }
    // Read once, it isn't said again.
    let read = rig_in(&server, Some(dir.path()));
    read.core.google_access_notice_shown();
    assert!(!noted(&dir));
    assert!(!remains(&rig_in(&server, Some(dir.path()))));
    drop(unanswered);
}

#[test]
fn a_confirmed_removal_leaves_no_note_unless_another_stands() {
    let server = server_for(ADA);
    let dir = Dir::new();
    let rig = rig_in(&server, Some(dir.path()));
    let account = signed_in(&rig);
    block_on(rig.core.remove_account(account)).unwrap();
    wait_for(|| !noted(&dir));
    assert!(!remains(&rig));
    // One Google didn't confirm is still to be told when a later one is confirmed.
    rig.core.signins.revoking_fails.store(true, Ordering::Relaxed);
    let account = signed_in(&rig);
    block_on(rig.core.remove_account(account)).unwrap();
    assert!(told_access_remains(&rig));
    rig.core.signins.revoking_fails.store(false, Ordering::Relaxed);
    let account = signed_in(&rig);
    block_on(rig.core.remove_account(account)).unwrap();
    wait_for(|| rig.core.signins.revoked.lock().unwrap().len() == 3);
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(noted(&dir));
}

/// Everything is removed but the note, which names nobody: also when the next start finishes the removal.
#[test]
fn the_note_outlives_the_removal_of_the_phones_data() {
    let server = server_for(ADA);
    let dir = Dir::new();
    let first = rig_in(&server, Some(dir.path()));
    signed_in(&first);
    block_on(first.core.delete_local_data()).unwrap();
    assert!(noted(&dir));
    drop(first);
    crate::keep::remove_mailbox(dir.path().to_string()).unwrap();
    assert!(remains(&rig_in(&server, Some(dir.path()))));
}

/// Giving a sign-in back ends every one of that Google user's: a new one waits until Google has answered,
/// and can be called off meanwhile.
#[test]
fn a_new_sign_in_waits_for_a_revocation_under_way() {
    let server = server_for(ADA);
    let rig = rig(&server);
    let account = signed_in(&rig);
    let pages = || rig.phone.pages.lock().unwrap().len();
    let unanswered = rig.core.signins.revoke_gate.lock().unwrap();
    block_on(rig.core.remove_account(account)).unwrap();
    let outcome = std::thread::scope(|scope| {
        let signing_in = scope.spawn(|| sign_in(&rig, ""));
        std::thread::sleep(std::time::Duration::from_millis(300));
        assert_eq!(pages(), 1, "no page while Google is asked");
        rig.core.cancel_sign_in();
        signing_in.join().unwrap()
    });
    assert_eq!((outcome, pages()), (SignInOutcome::Cancelled, 1));
    std::thread::scope(|scope| {
        let signing_in = scope.spawn(|| sign_in(&rig, ""));
        std::thread::sleep(std::time::Duration::from_millis(100));
        drop(unanswered);
        assert!(matches!(signing_in.join().unwrap(), SignInOutcome::SignedIn { .. }));
    });
    assert_eq!((pages(), rig.core.signins.revoked.lock().unwrap().len()), (2, 1));
}

/// Google won't hand out what was asked for, on its page or at its token address: it gave nothing, and
/// neither "leave Gmail ticked" nor "access stands at Google" is said.
#[test]
fn a_scope_google_refuses_is_not_a_sign_in_without_mail() {
    let server = TokenServer::start(|_| (400, r#"{"error":"invalid_scope"}"#.into()));
    let rig = rig(&server);
    for tail in [BACK, "?error=invalid_scope&state={state}"] {
        comes_back_with(&rig, tail);
        let outcome = sign_in(&rig, "");
        assert!(matches!(outcome, SignInOutcome::Failed { .. }), "{tail}: {outcome:?}");
        assert!(!remains(&rig), "{tail}");
    }
}
/// The phone's store won't keep the new sign-in: that is said, and the one it had stays.
#[test]
fn signing_in_again_says_when_the_store_did_not_keep_it() {
    let server = server_for(ADA);
    let rig = rig(&server);
    let account = signed_in(&rig);
    *rig.phone.secrets.kept.lock().unwrap() = vec![(KEY.into(), "older".into())];
    rig.phone.secrets.refuse.store(true, Ordering::Relaxed);
    let Err(CoreError::Failed { reason }) = block_on(rig.core.sign_in(account)) else { panic!("taken") };
    assert!(reason.contains("secure store"), "{reason}");
    assert_eq!(rig.secret(KEY).as_deref(), Some("older"));
    assert!(!remains(&rig), "the account goes on with the one it had");
    // With none left to go on with, the access stands for nothing here.
    block_on(rig.core.call({
        let sync = rig.core.sync.clone();
        move |s| {
            sync.forget_account(s, account);
            Ok(())
        }
    }))
    .unwrap();
    rig.phone.secrets.kept.lock().unwrap().clear();
    assert!(block_on(rig.core.sign_in(account)).is_err());
    assert!(remains(&rig));
}

/// The store takes one write and no more: what it took is still there when the sign-in is said to be in.
#[test]
fn a_store_that_takes_one_write_alone_keeps_the_sign_in() {
    let server = server_for(ADA);
    let rig = rig(&server);
    let once = || *rig.phone.secrets.writes_left.lock().unwrap() = Some(1);
    once();
    let account = signed_in(&rig);
    assert_eq!(rig.secret(KEY).as_deref(), Some("refresh-1"));
    *rig.phone.secrets.kept.lock().unwrap() = vec![(KEY.into(), "older".into())];
    once();
    block_on(rig.core.sign_in(account)).unwrap();
    assert_eq!(rig.secret(KEY).as_deref(), Some("refresh-1"));
}

/// The disk won't take the note when a removal begins, and would once the mail made room on it.
#[cfg(unix)]
#[test]
fn a_note_the_disk_refused_is_written_when_there_is_room_again() {
    use crate::keep_tests::set_mode;
    let server = server_for(ADA);
    let dir = Dir::new();
    let folder = std::path::PathBuf::from(dir.path());
    let rig = rig_in(&server, Some(dir.path()));
    let account = signed_in(&rig);
    rig.core.signins.revoking_fails.store(true, Ordering::Relaxed);
    let unanswered = rig.core.signins.revoke_gate.lock().unwrap();
    set_mode(&folder, 0o500);
    block_on(rig.core.remove_account(account)).unwrap();
    assert!(!noted(&dir));
    set_mode(&folder, 0o700);
    drop(unanswered);
    assert!(told_access_remains(&rig));
    assert!(noted(&dir));

    // Everything on the phone removed, likewise.
    rig.core.google_access_notice_shown();
    signed_in(&rig);
    assert!(!noted(&dir));
    set_mode(&folder, 0o500);
    *rig.phone.secrets.on_delete.lock().unwrap() = Some(Box::new(move || set_mode(&folder, 0o700)));
    block_on(rig.core.delete_local_data()).unwrap();
    assert!(noted(&dir) && remains(&rig));
}
